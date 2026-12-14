//! Checks that plugins either handle suspend or can keep running.

use alloc::{format, string::String, vec::Vec};

use ganzir::{Kind, LogicDefinition, Message, PluginId, Roster, Stopping};

use crate::messages::Suspended;

#[derive(Debug, Clone)]
struct Decision {
    name: &'static str,
    matches: fn(&Roster, PluginId) -> bool,
}

/// Declares which self-starting plugins may continue working during a suspend.
///
/// A plugin that handles [`Suspended`] participates automatically. An on-demand
/// provider can handle Requests, follow-up Responses and Outcomes, and Stopping
/// without a decision. Each decision applies to every instance of its logic type.
#[derive(Debug, Clone, Default)]
pub struct Decisions(Vec<Decision>);

impl Decisions {
    /// Permits every plugin of logic type `L` to keep running during a suspend.
    ///
    /// Preflight rejects the decision if `L` is absent or handles [`Suspended`].
    #[must_use]
    pub fn keeps_running<L: LogicDefinition>(mut self) -> Self {
        self.0.push(Decision {
            name: core::any::type_name::<L>(),
            matches: Roster::is_logic::<L>,
        });
        self
    }

    pub(super) fn check(&self, own_id: PluginId, roster: &Roster) -> Vec<String> {
        let mut findings = Vec::new();
        for decision in &self.0 {
            if !roster
                .iter()
                .any(|(id, _)| id != own_id && (decision.matches)(roster, id))
            {
                findings.push(format!(
                    "suspend decision names absent plugin logic {}",
                    decision.name
                ));
            }
        }

        for label in roster.labels().filter(|label| label.id != own_id) {
            let id = label.id;
            let name = &label.name;
            let decisions = self
                .0
                .iter()
                .filter(|decision| (decision.matches)(roster, id))
                .count();
            if decisions > 1 {
                findings.push(format!("write only one suspend decision for {name}"));
            }
            match (roster.handles::<Suspended>(id), decisions > 0) {
                (true, true) => {
                    findings.push(format!("{name} handles Suspended; remove keeps_running"))
                }
                (true, false) | (false, true) => {}
                (false, false) if request_only(roster, id) => {}
                (false, false) => findings.push(format!(
                    "{name} can start work; handle Suspended or write keeps_running::<{}>()",
                    label.type_path,
                )),
            }
        }
        findings.sort_unstable();
        findings.dedup();
        findings
    }
}

fn request_only(roster: &Roster, id: PluginId) -> bool {
    // A provider can receive a Response or Outcome only after sending a Request or Command.
    let has_request = roster.inputs(id).any(|(_, kind)| kind == Kind::Request);
    let mut handles_stopping = roster.handles::<Stopping>(id);
    roster.inputs(id).all(|(name, kind)| match kind {
        Kind::Request => true,
        Kind::Response | Kind::Outcome => has_request,
        Kind::Fact if name == <Stopping as Message>::NAME => core::mem::take(&mut handles_stopping),
        _ => false,
    })
}
