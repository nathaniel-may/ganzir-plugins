//! A confirmation's line: its own kind and glyph, and `of` naming the Fact
//! it confirms.
// design-basis:ganzir-log/log-format
// https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/product/fact-confirmation.md
#![allow(clippy::expect_used, reason = "tests")]

extern crate alloc;

use alloc::borrow::Cow;
use core::convert::Infallible;

use ganzir::{App, Logic, LogicDefinition, Out, ShutdownRequested, Started, Wiring};
use ganzir_ecosystem_sim::Sim;
use ganzir_log::{Format, Level, LogLevels, LogWitness};
use ganzir_sim::{SimConfig, SimExit, run_with};
use serde_json::Value;

/// Fact: what the plugin sends.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Ask;
/// Fact: the confirmation of [`Ask`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Asked;
ganzir_macros::fact!(Ask, Asked);

ganzir_macros::messages! {
    #[derive(serde::Serialize)]
    pub enum Msg {
        Ask(Ask),
        Asked(Asked),
    }
}

/// Sends `Ask` on `Started`, naming `Asked`, and stops once confirmed.
struct Asker;
impl Asker {
    fn on_started(&mut self, _: &Started, out: &mut Out<Msg, Self>) {
        out.send_then(Ask, Asked);
    }
    fn on_asked(&mut self, _: &Asked, out: &mut Out<Msg, Self>) {
        out.send(ShutdownRequested);
    }
}
impl LogicDefinition for Asker {
    type Command = Infallible;
    type Outcome = Infallible;
    fn name() -> Cow<'static, str> {
        "asker".into()
    }
}
impl Logic<Msg> for Asker {
    fn wire(w: &mut Wiring<Self, Msg>) {
        w.on(Self::on_started)
            .on(Self::on_asked)
            .confirmation::<Asked>();
    }
}

fn lines(format: Format) -> Vec<String> {
    let logging = ganzir_log_sim::install(LogLevels::default(), format, None);
    let (sink, capture) = logging.capture(format, None);
    let app = App::<Sim, Msg>::builder()
        .add_plugin(Asker)
        .build()
        .expect("preflight");
    let mut witness = LogWitness::for_app(&app, |_| Level::Info, sink);
    let exit = run_with(app, SimConfig::default(), &(), &mut witness);
    assert!(matches!(exit.exit, SimExit::Exited(_)), "{:?}", exit.exit);
    capture.lines()
}

#[test]
fn a_confirmation_has_its_own_glyph_and_names_its_fact() {
    let text = lines(Format::Text);
    let ask = text
        .iter()
        .find(|line| line.contains(" • Ask "))
        .expect("the Ask line");
    let seq = ask.split(' ').nth(2).expect("SEQ").trim_start_matches('#');
    let asked = text
        .iter()
        .find(|line| line.contains(" ✓ Asked "))
        .expect("the confirmation line");
    assert!(asked.contains(" 0:asker ✓ Asked - "), "{asked}");
    assert!(asked.ends_with(&format!(" of={seq}")), "{asked}");
}

#[test]
fn a_confirmations_json_line_links_its_fact() {
    let json: Vec<Value> = lines(Format::Json)
        .iter()
        .map(|line| serde_json::from_str(line).expect("JSON line"))
        .collect();
    let ask = json
        .iter()
        .find(|line| line["name"] == "Ask")
        .expect("the Ask line");
    assert_eq!(ask["kind"], "fact");
    assert_eq!(ask.get("of"), None);
    let asked = json
        .iter()
        .find(|line| line["name"] == "Asked")
        .expect("the confirmation line");
    assert_eq!(asked["kind"], "confirmation");
    assert_eq!(asked["plugin"], "0:asker");
    assert_eq!(asked["of"], ask["seq"]);
    assert_eq!(asked["cause"], ask["seq"], "nobody handles Ask");
}

#[test]
fn of_comes_before_took_when_a_head_sets_both() {
    use ganzir_log::{Head, Kind, Payload, render};
    let head = Head {
        of: Some(3),
        took_ms: Some(5),
        ..Head::new(0, Level::Info, Kind::Log)
    };
    let payload = Payload::adapter_line("both", alloc::collections::BTreeMap::new());
    let line = render(Format::Text, &head, &payload, None).line;
    let of = line.find(" of=3").expect("of in the tail");
    let took = line.find(" took=5ms").expect("took in the tail");
    assert!(of < took, "{line}");
}
