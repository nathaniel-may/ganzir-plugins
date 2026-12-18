//! Check the live command's token-only path against a loopback GitHub stub.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

use serde_json::{Value, json};

use super::*;

#[test]
fn selected_token_check_runs_the_command_against_a_stub() {
    token_check_with_metadata(r#"{"full_name":"octo/scratchpad","private":true}"#, false);
}

#[test]
fn a_repeated_key_in_fixture_metadata_fails_the_live_check() {
    token_check_with_metadata(
        r#"{"full_name":"octo/scratchpad","private":false,"private":true}"#,
        true,
    );
}

fn token_check_with_metadata(metadata: &'static str, repeated: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    let stub = thread::spawn(move || {
        let grant = json!({
            "token": "ghs_live_check_fixture",
            "expires_at": "2099-01-01T00:00:00Z",
            "permissions": {"metadata": "read"},
            "repositories": [{"full_name": "octo/scratchpad"}],
        });
        let script = [
            (
                "GET /repos/octo/scratchpad/installation",
                200,
                json!({"id": 91, "account": {"login": "octo"}}).to_string(),
            ),
            (
                "POST /app/installations/91/access_tokens",
                201,
                grant.to_string(),
            ),
            ("GET /repos/octo/scratchpad", 200, metadata.to_owned()),
            (
                "POST /app/installations/91/access_tokens",
                201,
                grant.to_string(),
            ),
        ];
        let exchanges = if repeated { 3 } else { script.len() };
        for (request, status, body) in script.into_iter().take(exchanges) {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut socket = BufReader::new(socket);
            let mut line = String::new();
            socket.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), format!("{request} HTTP/1.1"));
            let mut length = 0;
            let mut valid_auth = false;
            loop {
                line.clear();
                assert_ne!(socket.read_line(&mut line).unwrap(), 0);
                let header = line.trim_end().to_ascii_lowercase();
                if header.is_empty() {
                    break;
                }
                if let Some(value) = header.strip_prefix("content-length: ") {
                    length = value.parse().unwrap();
                }
                if let Some(value) = header.strip_prefix("authorization: bearer ") {
                    valid_auth = if request == "GET /repos/octo/scratchpad" {
                        value == "ghs_live_check_fixture"
                    } else {
                        value.split('.').count() == 3
                    };
                }
            }
            assert!(valid_auth);
            if request.starts_with("POST") {
                let mut payload = vec![0; length];
                socket.read_exact(&mut payload).unwrap();
                let payload: Value = serde_json::from_slice(&payload).unwrap();
                assert_eq!(
                    payload,
                    json!({"repositories": ["scratchpad"], "permissions": {"metadata": "read"}})
                );
            }
            write!(socket.get_mut(), "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let args = Args::try_parse_from([
        "plugins-live-check",
        "--app-id",
        "123",
        "--private-key",
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../ganzir-github-app/tests/fixtures/test-only-app-key.pem"
        ),
        "--repo",
        "octo/scratchpad",
        "--only",
        "token-app-metadata",
    ])
    .unwrap();
    let mut report = Report::default();
    let outcome = run(args, &mut report, &api);
    if repeated {
        assert_eq!(
            outcome.unwrap_err(),
            "GitHub's answer contains a repeated JSON object key"
        );
        assert_eq!(report.counts, [0, 0, 0]);
    } else {
        outcome.unwrap();
        assert_eq!(report.counts, [1, 0, 0]);
        assert_eq!(report.seen, BTreeSet::from(["token-app-metadata".into()]));
    }
    stub.join().unwrap();
}
