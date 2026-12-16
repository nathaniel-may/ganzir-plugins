use std::{borrow::Cow, convert::Infallible};

use ganzir::{
    Answer, App, Logic, LogicDefinition, Out, RequestId, ShutdownRequested, Started, Wiring,
};
use ganzir_http_client::{Outcome, Request, Response, Settings};
use ganzir_http_client_tokio::{NoLogins, reqwest, reqwest_plugin};
use ganzir_run::{InstanceId, NoWitness};

ganzir_macros::messages! {
    enum Messages {
        HttpRequest(Request<()>),
        HttpResponse(Response<()>),
        HttpOutcome(Outcome<()>),
    }
}

struct Get(String);

impl LogicDefinition for Get {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "get".into()
    }
}

impl Logic<Messages> for Get {
    fn wire(w: &mut Wiring<Self, Messages>) {
        w.on(
            |this: &mut Self, _: &Started, out: &mut Out<Messages, Self>| {
                let _ =
                    out.request(Request::get(this.0.clone()).for_purpose("Read service status"));
            },
        )
        .on(
            |_: &mut Self,
             answer: Answer<'_, Request<()>>,
             _: RequestId<Request<()>>,
             out: &mut Out<Messages, Self>| {
                if let Answer::Response(response) = answer {
                    println!("{:?}", response.answer());
                }
                out.send(ShutdownRequested);
            },
        );
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::args()
        .nth(1)
        .ok_or("supply an absolute HTTP URL")?;
    let http = reqwest_plugin(reqwest::Client::builder(), NoLogins, Settings::default())?;
    let app = App::builder()
        .add_plugin(http)
        .add_plugin(Get(url))
        .build()
        .map_err(|report| format!("{report:?}"))?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let _ = ganzir_tokio::run(
        ganzir_tokio::MultiThread::try_from(runtime)?,
        app,
        Default::default(),
        &(),
        InstanceId::from_seed(0),
        &mut NoWitness,
    );
    Ok(())
}
