//! A git server on this machine, which can lose, delay and refuse on demand.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};

use crate::world::{git, isolated};

/// What the server does with a request.
#[derive(Clone)]
pub enum Act {
    Serve,
    /// Answers with this status, and a Location if one is given.
    Status(u16, Option<String>),
    /// Closes the connection without acting.
    DropBefore,
    /// Acts, and closes the connection without an answer.
    DropAfter,
    /// Acts, and never answers.
    Hang,
    /// Moves a branch from outside and then acts.
    MoveFirst(String, String),
}

/// When the server ends a connection that it doesn't say it closes.
///
/// Both are after one answer, and as late as can be: the next request is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SilentClose {
    /// Throws the next request away.
    BeforeActing,
    /// Acts on the next request, and doesn't answer it.
    AfterActing,
}

/// One request, as the server saw it.
#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub authorization: Option<String>,
}

impl Seen {
    /// Reports whether this is the request that moves a branch.
    pub fn is_push(&self) -> bool {
        self.method == "POST" && self.path.ends_with("/git-receive-pack")
    }
}

type Decide = Box<dyn Fn(&Seen) -> Act + Send>;

struct Inner {
    root: PathBuf,
    token: String,
    decide: Mutex<Decide>,
    seen: Mutex<Vec<Seen>>,
    silent: Mutex<Option<SilentClose>>,
    cut: Mutex<usize>,
}

#[derive(Clone)]
pub struct GitServer {
    pub origin: String,
    inner: Arc<Inner>,
}

impl GitServer {
    /// Serves the repositories under `root` to whoever has the token.
    pub fn start(root: &Path, token: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let inner = Arc::new(Inner {
            root: root.into(),
            token: token.into(),
            decide: Mutex::new(Box::new(|_| Act::Serve)),
            seen: Mutex::default(),
            silent: Mutex::default(),
            cut: Mutex::default(),
        });
        let server = Self {
            origin,
            inner: Arc::clone(&inner),
        };
        std::thread::spawn(move || {
            for stream in listener.incoming().map_while(Result::ok) {
                let inner = Arc::clone(&inner);
                std::thread::spawn(move || {
                    let mut used = false;
                    while inner.answer(&stream, used).is_some() {
                        used = true;
                    }
                });
            }
        });
        server
    }

    /// Decides what to do with every later request.
    pub fn on_request(&self, decide: impl Fn(&Seen) -> Act + Send + 'static) {
        *self.inner.decide.lock().unwrap() = Box::new(decide);
    }

    /// Treats the push like this, and serves everything else.
    pub fn on_push(&self, act: Act) {
        self.on_request(move |seen| {
            if seen.is_push() {
                act.clone()
            } else {
                Act::Serve
            }
        });
    }

    /// Answers one request on each later connection, and then closes it without having said so.
    pub fn close_silently(&self, when: SilentClose) {
        *self.inner.silent.lock().unwrap() = Some(when);
    }

    /// Answers every later request as asked again, and closes a connection only when it says so.
    pub fn close_normally(&self) {
        *self.inner.silent.lock().unwrap() = None;
    }

    /// Counts the requests that were lost with a connection that closed silently.
    pub fn cut(&self) -> usize {
        *self.inner.cut.lock().unwrap()
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.inner.seen.lock().unwrap().clone()
    }

    pub fn pushes(&self) -> usize {
        self.seen().iter().filter(|seen| seen.is_push()).count()
    }
}

impl Inner {
    /// Answers one request, and returns None when the connection is over.
    ///
    /// `used` tells that the connection had a request before this one.
    fn answer(&self, stream: &TcpStream, used: bool) -> Option<()> {
        let hang_up = || {
            let _ = stream.shutdown(Shutdown::Both);
            None
        };
        let silent = *self.silent.lock().unwrap();
        let cuts = silent.filter(|_| used);
        if cuts.is_some() && stream.peek(&mut [0]).is_ok_and(|length| length > 0) {
            *self.cut.lock().unwrap() += 1;
        }
        if cuts == Some(SilentClose::BeforeActing) {
            discard(stream);
            return hang_up();
        }
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let mut words = line.split_whitespace();
        let (method, target) = (words.next()?.to_owned(), words.next()?.to_owned());
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).ok()?;
            let Some((name, value)) = line.trim_end().split_once(':') else {
                break;
            };
            headers.push((name.to_ascii_lowercase(), value.trim().to_owned()));
        }
        let header = |name: &str| {
            let found = headers.iter().find(|(held, _)| held == name);
            found.map(|(_, value)| value.clone())
        };
        let mut body = Vec::new();
        if let Some(length) = header("content-length") {
            body.resize(length.parse().unwrap(), 0);
            reader.read_exact(&mut body).ok()?;
        } else if header("transfer-encoding").as_deref() == Some("chunked") {
            loop {
                let mut size = String::new();
                reader.read_line(&mut size).ok()?;
                let size = usize::from_str_radix(size.trim(), 16).ok()?;
                let start = body.len();
                body.resize(start + size + 2, 0);
                reader.read_exact(&mut body[start..]).ok()?;
                body.truncate(start + size);
                if size == 0 {
                    break;
                }
            }
        }
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        let seen = Seen {
            method: method.clone(),
            path: path.into(),
            authorization: header("authorization"),
        };
        self.seen.lock().unwrap().push(seen.clone());
        let act = match cuts {
            Some(_) => Act::DropAfter,
            None => (self.decide.lock().unwrap())(&seen),
        };
        let closes = silent.is_none() && header("connection").as_deref() == Some("close");
        let reply = |status: u16, headers: &str, body: &[u8]| {
            // RFC 9112, section 9.6: a server that was asked to close says that it does.
            let close = if closes { "Connection: close\r\n" } else { "" };
            respond(stream, status, &format!("{headers}{close}"), body)?;
            if closes { hang_up() } else { Some(()) }
        };
        match &act {
            Act::Serve | Act::DropAfter | Act::Hang => {}
            Act::Status(status, location) => {
                let location = location.as_ref().map_or(String::new(), |location| {
                    format!("Location: {location}\r\n")
                });
                return reply(*status, &location, b"");
            }
            Act::DropBefore => return hang_up(),
            Act::MoveFirst(name, commit) => {
                let repository = self.root.join("octo/widgets.git");
                git(&repository, &["update-ref", name, commit]);
            }
        }
        let login = STANDARD.encode(format!("x-access-token:{}", self.token));
        if seen.authorization != Some(format!("Basic {login}")) {
            let challenge = "WWW-Authenticate: Basic realm=\"GitHub\"\r\n";
            return reply(401, challenge, b"");
        }
        let mut backend = isolated(&self.root);
        backend
            .arg("http-backend")
            .env("GIT_PROJECT_ROOT", &self.root)
            .env("GIT_HTTP_EXPORT_ALL", "1")
            .env("REMOTE_USER", "app")
            .env("REQUEST_METHOD", &method)
            .env("PATH_INFO", path)
            .env("QUERY_STRING", query)
            .env("CONTENT_TYPE", header("content-type").unwrap_or_default())
            .env("GIT_PROTOCOL", header("git-protocol").unwrap_or_default())
            .env(
                "HTTP_CONTENT_ENCODING",
                header("content-encoding").unwrap_or_default(),
            );
        let answer = feed(backend, &body);
        match act {
            Act::DropAfter => return hang_up(),
            Act::Hang => {
                // Until the client gives up.
                let _ = reader.read(&mut [0]);
                return None;
            }
            _ => {}
        }
        let split = answer.windows(4).position(|end| end == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&answer[..split]).into_owned();
        let (mut status, mut others) = (200, String::new());
        for line in head.lines() {
            match line.strip_prefix("Status: ") {
                Some(code) => status = code.split(' ').next()?.parse().ok()?,
                None => others.push_str(&format!("{line}\r\n")),
            }
        }
        reply(status, &others, &answer[split + 4..])
    }
}

/// Reads what is on its way, up to more than git can send a second time.
fn discard(mut stream: &TcpStream) {
    let pause = Duration::from_millis(200);
    stream.set_read_timeout(Some(pause)).unwrap();
    let mut buffer = [0; 64 * 1024];
    let mut left: usize = 2 * 1024 * 1024;
    while left > 0 {
        match stream.read(&mut buffer) {
            Ok(length) if length > 0 => left = left.saturating_sub(length),
            _ => break,
        }
    }
}

fn respond(mut stream: &TcpStream, status: u16, headers: &str, body: &[u8]) -> Option<()> {
    let head = format!(
        "HTTP/1.1 {status} Status\r\n{headers}Content-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).ok()?;
    stream.write_all(body).ok()
}

fn feed(mut command: Command, input: &[u8]) -> Vec<u8> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            // The backend may not want it all.
            let _ = stdin.write_all(input);
        });
        child.wait_with_output().unwrap().stdout
    })
}
