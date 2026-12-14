//! A Request's own limits win over the plugin's Settings, higher or lower.

use std::time::Duration;

use ganzir_http_client::{
    Answer, BodyError, NeverSent, Request, Response, Settings, Uncertain, WireRequest,
};
use ganzir_http_client_tokio::{Client, Dispatch, Incoming, NoLogins, SendError, Task, exchange};

/// Answers 200 with `body` after `delay`, once it has the permit to send.
struct Slow {
    delay: Duration,
    body: &'static [u8],
}

impl Client for Slow {
    fn send(&self, _: WireRequest, dispatch: Dispatch) -> Task<'_, Result<Incoming, SendError>> {
        Box::pin(async move {
            if !dispatch.begin() {
                return Err(SendError::NeverSent(NeverSent::Deadline));
            }
            tokio::time::sleep(self.delay).await;
            Ok(Incoming::complete(200, vec![], self.body.to_vec()))
        })
    }
}

fn send(client: &Slow, request: Request, settings: Settings) -> Response {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(exchange(client, &NoLogins, request, settings))
}

fn get() -> Request {
    Request::get("https://example.test/data")
}

#[test]
fn a_request_can_raise_either_limit_above_the_settings() {
    let tight = Settings {
        timeout_ms: 50,
        max_body_bytes: 4,
    };
    let slow = Slow {
        delay: Duration::from_millis(200),
        body: b"ok",
    };
    assert_eq!(
        send(&slow, get(), tight).answer(),
        &Answer::MayHaveBeenReceived(Uncertain::Deadline)
    );
    let answered = send(&slow, get().with_timeout_ms(5_000), tight);
    assert!(matches!(
        answered.answer(),
        Answer::Answered { status: 200, .. }
    ));

    let large = Slow {
        delay: Duration::ZERO,
        body: b"large",
    };
    assert!(matches!(
        send(&large, get(), tight).answer(),
        Answer::BodyUnreadable {
            reason: BodyError::TooLarge,
            ..
        }
    ));
    let kept = send(&large, get().with_max_body_bytes(8), tight);
    assert!(matches!(
        kept.answer(),
        Answer::Answered { status: 200, .. }
    ));
}

#[test]
fn a_request_can_lower_either_limit_below_the_settings() {
    let roomy = Settings::default();
    let slow = Slow {
        delay: Duration::from_millis(200),
        body: b"ok",
    };
    assert!(matches!(
        send(&slow, get(), roomy).answer(),
        Answer::Answered { status: 200, .. }
    ));
    assert_eq!(
        send(&slow, get().with_timeout_ms(50), roomy).answer(),
        &Answer::MayHaveBeenReceived(Uncertain::Deadline)
    );

    let large = Slow {
        delay: Duration::ZERO,
        body: b"large",
    };
    assert!(matches!(
        send(&large, get().with_max_body_bytes(4), roomy).answer(),
        Answer::BodyUnreadable {
            reason: BodyError::TooLarge,
            ..
        }
    ));
}

#[test]
fn the_largest_limits_neither_overflow_nor_panic() {
    let client = Slow {
        delay: Duration::ZERO,
        body: b"ok",
    };
    let request = get()
        .with_timeout_ms(u64::MAX)
        .with_max_body_bytes(usize::MAX);
    let answer = send(&client, request, Settings::default());
    assert!(matches!(
        answer.answer(),
        Answer::Answered { status: 200, .. }
    ));
}
