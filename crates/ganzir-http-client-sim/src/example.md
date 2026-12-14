## Examples

Follow at most two redirects to application-approved destinations. The login
signs again for the second address and stays on its own origin.

```
use std::{borrow::Cow, convert::Infallible};

use ganzir::{Answer, App, Logic, LogicDefinition, Out, RequestId, ShutdownRequested, Started, Wiring};
use ganzir_sim::{Recorder, SimConfig, SimExit};
use ganzir_http_client::{Header, Login, LoginRequest, Outcome, RedirectBody, Request, Response, Settings};
use ganzir_http_client_sim::{Network, Plan, Route, WireResponse, plugin};

#[derive(Clone, PartialEq, Eq)]
struct Account;
impl Login for Account {
    fn name(&self) -> &str { "weather" }
}

ganzir_macros::messages! {
    enum Messages {
        HttpRequest(Request<Account>),
        HttpResponse(Response<Account>),
        HttpOutcome(Outcome<Account>),
    }
}

struct ReadForecast { redirects_left: u8 }

impl LogicDefinition for ReadForecast {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> { "read-forecast".into() }
}

impl Logic<Messages> for ReadForecast {
    fn wire(w: &mut Wiring<Self, Messages>) {
        w.on(|_: &mut Self, _: &Started, out: &mut Out<Messages, Self>| {
            let _ = out.request(Request::get("https://weather.example/today").with_login(Account));
        }).on(|this: &mut Self, answer: Answer<'_, Request<Account>>, _: RequestId<Request<Account>>,
                out: &mut Out<Messages, Self>| {
            if let Answer::Response(response) = answer
                && this.redirects_left > 0
                && let Ok(next) = response.redirect_request(RedirectBody::SameOrigin)
                && matches!(next.url(), "https://weather.example/current" | "https://cdn.example/forecast")
            {
                this.redirects_left -= 1;
                let _ = out.request(next);
                return;
            }
            out.send(ShutdownRequested);
        });
    }
}

# fn redirect(target: &str) -> Plan {
#     Plan::Answer(WireResponse::new(307, vec![Header::new("location", target)], Ok(vec![])))
# }
let network = Network::default();
network.push(Route::new(|wire| wire.url() == "https://weather.example/today", redirect("/current")));
network.push(Route::new(|wire| wire.url() == "https://weather.example/current",
    redirect("https://cdn.example/forecast")));
network.push(Route::new(|wire| wire.url() == "https://cdn.example/forecast",
    Plan::Answer(WireResponse::new(200, vec![], Ok(b"sunny".to_vec())))));

let http = plugin(network.clone(), |_: &Account, mut wire: LoginRequest<'_>| {
    // Use an address-dependent stand-in for a real signature in simulation.
    let signature = format!("signed {}", wire.request().url());
    wire.set_header(Header::new("authorization", signature));
    Ok(None)
}, Settings::default());

let app = App::builder()
    .add_plugin(http)
    .add_plugin(ReadForecast { redirects_left: 2 })
    .build()
    .map_err(|report| format!("{report:?}"))?;
let result = ganzir_sim::run(app, SimConfig::default(), &mut Recorder::new());
assert!(matches!(result.exit, SimExit::Exited(ganzir::ExitReason::Clean)));
let attempts = network.attempts();
assert_eq!(attempts.len(), 3);
for attempt in &attempts[..2] {
    let signature = format!("signed {}", attempt.wire.url());
    assert_eq!(attempt.wire.headers()[0].value(), signature.as_bytes());
}
assert!(attempts[2].wire.headers().is_empty());
# Ok::<(), String>(())
```
