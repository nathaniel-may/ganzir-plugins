//! That a redirect of the App's requests is an answer: through the shared HTTP
//! client, nothing is sent to the address it names.

use std::sync::{Arc, Mutex};

use ganzir_github_app::startup::{installation_path, repository_installation};
use ganzir_github_app::{
    AppAuth, AppKey, GithubApp, Installation, Level, Permission, Permissions, Repository,
    permissions, system_clock,
};
use ganzir_http_client_tokio::Reqwest;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const READ: Permissions = permissions![(Permission::ISSUES, Level::Read)];

/// One request as a server received it.
#[derive(Clone)]
struct Seen {
    line: String,
    jwt: String,
}

/// A local server: what it received, and the port it listens on.
struct Server {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    /// Redirects every request to `location` with `status`. The address and the
    /// body both repeat the JWT.
    async fn redirecting(status: u16, location: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let request = read(&mut stream).await;
                let to = format!("{location}?{}", request.jwt);
                let body = format!(r#"{{"message": "Moved to {to}"}}"#);
                record.lock().unwrap().push(request);
                let answer = format!(
                    "HTTP/1.1 {status} Status\r\nlocation: {to}\r\ncontent-length: {}\r\n\
                     connection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        Self { port, seen }
    }

    fn lines(&self) -> Vec<String> {
        let seen = self.seen.lock().unwrap();
        seen.iter().map(|seen| seen.line.clone()).collect()
    }

    /// The App, sending its requests to this server.
    fn auth(&self) -> AppAuth {
        AppAuth::new(
            AppKey::for_tests().unwrap(),
            42,
            Reqwest::new(reqwest::Client::builder().no_proxy()).unwrap(),
            format!("http://127.0.0.1:{}", self.port),
            system_clock(),
        )
    }

    /// `error` gives `status`, and holds no part of a JWT that was sent.
    fn assert_reported(&self, error: &str, status: u16) {
        assert!(error.contains(&format!("answered {status}")), "{error}");
        for request in self.seen.lock().unwrap().iter() {
            for part in request.jwt.split('.') {
                assert!(!error.contains(part), "part of the JWT is in: {error}");
            }
        }
    }
}

/// Reads one request, headers and body.
async fn read(stream: &mut TcpStream) -> Seen {
    let mut request = Vec::new();
    loop {
        let mut chunk = [0; 4096];
        let read = stream.read(&mut chunk).await.unwrap();
        request.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&request);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            assert_ne!(read, 0, "the client closed before sending its request");
            continue;
        };
        let header = |name: &str| {
            head.lines().find_map(|line| {
                let (key, value) = line.split_once(": ")?;
                key.eq_ignore_ascii_case(name).then(|| value.to_owned())
            })
        };
        let length = header("content-length").map_or(0, |length| length.parse().unwrap());
        if body.len() >= length {
            return Seen {
                line: head.lines().next().unwrap().to_owned(),
                jwt: header("authorization")
                    .unwrap()
                    .strip_prefix("Bearer ")
                    .unwrap()
                    .to_owned(),
            };
        }
    }
}

fn repo() -> Repository {
    Repository {
        owner: "octo".into(),
        name: "widgets".into(),
    }
}

/// Every redirect status, each to the same host and to another one.
async fn every_redirect() -> Vec<(u16, Server, Server)> {
    let mut all = Vec::new();
    for status in [301, 302, 303, 307, 308] {
        for same_host in [true, false] {
            let other = Server::redirecting(302, "/second".into()).await;
            let location = if same_host {
                "/moved".into()
            } else {
                format!("http://localhost:{}/moved", other.port)
            };
            let github = Server::redirecting(status, location).await;
            all.push((status, github, other));
        }
    }
    all
}

#[tokio::test]
async fn a_redirected_read_sends_nothing_to_the_address_it_names() {
    for (status, github, other) in every_redirect().await {
        let answer = github.auth().get(&installation_path(&repo())).await;

        assert_eq!(answer.as_ref().unwrap().status, status);
        let error = repository_installation(&repo(), |_| answer, str::to_owned).unwrap_err();
        github.assert_reported(&format!("{error} {error:?}"), status);
        let read = "GET /repos/octo/widgets/installation HTTP/1.1";
        assert_eq!(github.lines(), [read], "{status}");
        assert!(other.lines().is_empty(), "the other host got a request");
    }
}

#[tokio::test]
async fn a_redirected_mint_sends_nothing_to_the_address_it_names() {
    for (status, github, other) in every_redirect().await {
        let installation = Installation {
            id: 7,
            account: "octo".into(),
        };
        let app = GithubApp::new(github.auth(), installation);

        let reused = app.token(&repo(), READ).await.unwrap_err();
        let fresh = app.mint_fresh(&[repo()], READ).await.unwrap_err();

        github.assert_reported(&format!("{reused} {reused:?}"), status);
        github.assert_reported(&format!("{fresh} {fresh:?}"), status);
        let mint = "POST /app/installations/7/access_tokens HTTP/1.1";
        assert_eq!(github.lines(), [mint; 2], "{status}");
        assert!(other.lines().is_empty(), "the other host got a request");
    }
}
