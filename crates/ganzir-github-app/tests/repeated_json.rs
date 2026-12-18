//! Exercise the App's JSON reads through the Tokio HTTP transport.

use ganzir_github_app::startup::app_slug;
use ganzir_github_app::{
    AppAuth, AppKey, FreshMintError, GithubApp, Installation, Permissions, Repository, system_clock,
};
use ganzir_http_client_tokio::Reqwest;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[tokio::test]
async fn startup_grants_and_error_diagnostics_reject_repeated_keys() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for (path, status, body) in [
            ("GET /app", 200, r#"{"slug":"first","slug":"second"}"#),
            ("GET /app", 200, "equal JWT keys"),
            ("GET /app", 200, "JWT key and placeholder"),
            (
                "POST /app/installations/7/access_tokens",
                201,
                r#"{"token":"test-token","expires_at":"2099-01-01T00:00:00Z",
                    "permissions":{"metadata":"read"},"repositories":[{"full_name":"octo/widgets"}],
                    "detail":[{"id":1,"id":2}]}"#,
            ),
            (
                "POST /app/installations/7/access_tokens",
                500,
                r#"{"message":"first","message":"second"}"#,
            ),
            (
                "POST /app/installations/7/access_tokens",
                201,
                "escaped JWT in grant",
            ),
        ] {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            assert_eq!(line.trim_end(), format!("{path} HTTP/1.1"));
            let mut length = 0;
            let mut jwt = None;
            loop {
                line.clear();
                assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                let (name, value) = line.split_once(':').unwrap();
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().unwrap();
                }
                if name.eq_ignore_ascii_case("authorization") {
                    jwt = value.trim().strip_prefix("Bearer ").map(str::to_owned);
                }
            }
            stream.read_exact(&mut vec![0; length]).await.unwrap();
            let body = match body {
                "equal JWT keys" => {
                    let jwt = jwt.unwrap();
                    let escaped = jwt.strip_prefix('e').unwrap();
                    format!(r#"{{"slug":"valid","{jwt}":1,"\u0065{escaped}":2}}"#)
                }
                "JWT key and placeholder" => {
                    let jwt = jwt.unwrap();
                    format!(r#"{{"slug":"valid","{jwt}":1,"\u003credacted>":2}}"#)
                }
                "escaped JWT in grant" => {
                    let jwt = jwt.unwrap();
                    let escaped = jwt.strip_prefix('e').unwrap();
                    format!(
                        r#"{{"token":"test-token","expires_at":"2099-01-01T00:00:00Z",
                            "permissions":{{"metadata":"read","\u0065{escaped}":"read"}},
                            "repositories":[{{"full_name":"octo/widgets"}}],"detail":"{jwt}"}}"#
                    )
                }
                body => body.to_owned(),
            };
            let reply = format!(
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len(),
            );
            stream.get_mut().write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let auth = AppAuth::new(
        AppKey::for_tests().unwrap(),
        42,
        Reqwest::new(reqwest::Client::builder().no_proxy()).unwrap(),
        url,
        system_clock(),
    );
    let startup = auth.get("/app").await;
    let error = app_slug(|_| startup, |text| auth.hide(text)).unwrap_err();
    assert!(error.to_string().contains("repeated"));

    let startup = auth.get("/app").await.unwrap();
    assert!(startup.repeated_json_key);
    let hidden = ganzir_json::decode(startup.body.as_bytes()).unwrap();
    assert_eq!(hidden["<redacted>"], 1);
    assert!(!format!("{startup:?}").contains("eyJ"));
    let error = app_slug(|_| Ok(startup), |text| auth.hide(text)).unwrap_err();
    assert!(error.to_string().contains("repeated object key"));
    assert!(!format!("{error} {error:?}").contains("eyJ"));

    let startup = auth.get("/app").await.unwrap();
    assert!(!startup.repeated_json_key);
    assert!(!startup.body.contains("eyJ"));
    let error = app_slug(|_| Ok(startup), |text| auth.hide(text)).unwrap_err();
    assert!(error.to_string().contains("repeated object key"));
    assert!(!format!("{error} {error:?}").contains("eyJ"));

    let app = GithubApp::new(
        auth,
        Installation {
            id: 7,
            account: "octo".into(),
        },
    );
    let repo = Repository {
        owner: "octo".into(),
        name: "widgets".into(),
    };
    for _ in 0..2 {
        let error = app
            .mint_fresh(std::slice::from_ref(&repo), Permissions::METADATA)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("repeated JSON object key"),
            "{error}"
        );
        assert!(!format!("{error:?}").contains("test-token"));
    }
    let error = app
        .mint_fresh(std::slice::from_ref(&repo), Permissions::METADATA)
        .await
        .unwrap_err();
    assert!(matches!(error, FreshMintError::GrantMismatch(_)));
    assert!(error.to_string().contains("<redacted>"));
    assert!(!format!("{error} {error:?}").contains("eyJ"));
    server.await.unwrap();
}
