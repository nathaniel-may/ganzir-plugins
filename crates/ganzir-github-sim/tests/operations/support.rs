//! Run one operation against a script and name its wire calls.

use super::*;

/// An operation paired with the Message enum its tests run it in.
pub trait Tested: Operation {
    fn run(self, client: &SimGithub) -> ResultOf<Self>;
}

macro_rules! tested {
    ($($messages:ident: $operation:ty),* $(,)?) => {$(
        application_messages!($messages, $operation);
        impl $crate::support::Tested for $operation {
            fn run(self, client: &SimGithub) -> ResultOf<Self> {
                execute::<_, $messages>(self, client, 0, None, None).0.expect("a Response")
            }
        }
    )*};
}
pub(crate) use tested;

pub const PULL: &str = "/repos/octo/widgets/pulls/3";
pub const ISSUE: &str = "/repos/octo/widgets/issues/3";
/// The second GitHub's Date names on every answer from [dated].
pub const NOW: u64 = 1_796_947_210;

pub fn call(method: Method, path: &str, body: Value) -> HttpCall {
    HttpCall {
        method,
        path: path.into(),
        body: Some(body),
    }
}

pub fn says(call: HttpCall, status: u16, body: Value) -> Exchange {
    Exchange::answer(call, 0, HttpAnswer::new(status, body))
}

pub fn dated(body: Value) -> HttpAnswer {
    let mut answer = ok(body);
    answer.date = Some(NOW);
    answer
}

/// A pull request with some fields replaced.
pub fn pull_with(changes: Value) -> Value {
    let mut pull = readable();
    pull["merged"] = json!(false);
    for (name, value) in changes.as_object().expect("fields") {
        pull[name] = value.clone();
    }
    pull
}

pub fn reads_pull(changes: Value) -> Exchange {
    Exchange::answer(pull_path(), 0, dated(pull_with(changes)))
}

/// Runs an operation and checks that it sent at most one mutation.
pub fn answer<O: Tested>(operation: O, script: Vec<Exchange>) -> ResultOf<O> {
    let client = SimGithub::scripted(script);
    let answer = operation.run(&client);
    assert!(client.mutations().count() <= 1);
    answer
}

/// Loses a write's reply in each of three ways and checks the answer to each.
///
/// The read back shows the write if it landed. Otherwise every probe shows
/// its absence, or the first one is refused.
pub fn lost_replies<O, T>(
    operation: &O,
    before: impl Fn() -> Vec<Exchange>,
    write: &HttpCall,
    read: &HttpCall,
    absent: &Value,
    present: &Value,
) -> T
where
    O: Tested<Mode = ganzir_github::Write, Output = T>,
    T: std::fmt::Debug + Clone + Eq + 'static,
{
    let probe = || {
        Exchange::when_landed(
            read.clone(),
            0,
            write.clone(),
            dated(absent.clone()),
            dated(present.clone()),
        )
    };
    let script = |landing, after: Vec<Exchange>| {
        let mut script = before();
        script.push(Exchange::lost(write.clone(), 1, landing));
        script.extend(after);
        script
    };
    let late = script(Some(500), vec![probe(), probe()]);
    let WriteAnswer::Done(output) = answer(operation.clone(), late) else {
        panic!("a landed write is found");
    };
    let never = script(None, (0..4).map(|_| probe()).collect());
    assert_eq!(answer(operation.clone(), never), WriteAnswer::Unknown);
    let hidden = script(Some(0), vec![says(read.clone(), 404, Value::Null)]);
    assert_eq!(answer(operation.clone(), hidden), WriteAnswer::Unknown);
    output
}
