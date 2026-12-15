//! Replays scripted config revisions on the simulation's virtual timeline.
//!
//! Give [`SimFile::new`] a startup revision and the edits to replay, then
//! pair it with [`file_plugin`](ganzir_config_live::file_plugin). The
//! Adapter reads the scripted text in memory and never opens a file.
//!
//! # Examples
//!
//! Script a full file revision for one second into the simulation.
//!
//! ```
//! use ganzir::App;
//! # use ganzir::Out;
//! use ganzir_config::{config_section, typed::{TypedLoader, restart_only}};
//! # use ganzir_config_live::{ConfigRejected, FileLogic, FileOutcome, Publish, TakesEffectOnRestart};
//! use ganzir_config_live_sim::SimFile;
//! use ganzir_ecosystem_sim::{Sim, VirtualTime};
//! use ganzir_sim::{Recorder, SimConfig};
//!
//! # struct Settings;
//! # config_section! {
//! #     plugin Settings;
//! #     restart struct Startup { port: u16 => "port" default = u16::default }
//! # }
//! # ganzir_macros::messages! {
//! #     enum Msg {
//! #         ConfigRejected(ConfigRejected),
//! #         FileOutcome(FileOutcome<()>),
//! #         TakesEffectOnRestart(TakesEffectOnRestart),
//! #     }
//! # }
//! # impl Publish<Msg> for () {
//! #     fn publish(&self, _: &mut Out<Msg, FileLogic<Self>>) {}
//! # }
//! let startup = TypedLoader::<Sim, _>::new(restart_only::<Settings, ()>("settings"))?
//!     .start(None)?;
//! let ((), file) = startup.assemble(|_| Ok::<_, core::convert::Infallible>(()))?;
//! let adapter = SimFile::new(file, [(VirtualTime(1_000), Some("[settings]\nport = 8080".into()))]);
//! let app = App::builder().add_plugin(ganzir_config_live::file_plugin(adapter)).build()?;
//! let config = SimConfig { shutdown_at: Some(VirtualTime(2_000)), ..SimConfig::default() };
//! let mut trace = Recorder::new();
//! ganzir_sim::run(app, config, &mut trace);
//! assert!(trace.delivered().any(|event| matches!(
//!     &event.msg, Msg::TakesEffectOnRestart(fact) if fact.section == "settings" && fact.key == "port"
//! )));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

use ganzir::Adapter;
use ganzir_config::Document;
use ganzir_config::typed::{BoundFile, Routes};
use ganzir_config_live::{ConfigCommand, FileOutcome};
use ganzir_ecosystem_sim::{Sim, SimCx, VirtualTime};

/// Schedules reload Outcomes for scripted config edits on the simulation's virtual timeline.
///
/// On [`ConfigCommand::Watch`], compares revisions in timestamp order
/// against the latest accepted revision. Equal timestamps keep input
/// order. The config logic ignores any Outcomes delivered after it
/// stops watching.
///
/// # Panics
///
/// Propagates any panic in the application's code during
/// [`BoundFile::reload`], such as one in a section's default, a field's
/// deserializer, the comparison of typed values or a live update's
/// constructor. Every scripted revision is loaded while handling
/// [`ConfigCommand::Watch`], so the panic surfaces when the watch
/// starts, before any Outcome is delivered, even if the edit that
/// causes it is due later.
pub struct SimFile<R: Routes> {
    file: BoundFile<Sim, R>,
    edits: Vec<(VirtualTime, Option<String>)>,
}

impl<R: Routes> SimFile<R> {
    /// Binds edits to the startup revision without parsing them.
    ///
    /// Each edit gives the full file text, or `None` for a deletion. On
    /// [`ConfigCommand::Watch`] the edits are loaded and scheduled as Outcomes.
    /// An edit already due arrives when watching starts.
    ///
    /// # Examples
    ///
    /// Use `None` to script removal of the file.
    ///
    /// ```
    /// use ganzir_config_live_sim::SimFile;
    /// use ganzir_ecosystem_sim::VirtualTime;
    /// # use ganzir_config::{Document, config_section, typed::{TypedLoader, restart_only}};
    /// # use ganzir_ecosystem_sim::Sim;
    /// # struct Settings;
    /// # config_section! {
    /// #     plugin Settings;
    /// #     restart struct Startup { port: u16 => "port" default = u16::default }
    /// # }
    /// # let document = Document::parse(Some("[settings]\nport = 8080"))?;
    /// # let startup = TypedLoader::<Sim, _>::new(restart_only::<Settings, ()>("settings"))?
    /// #     .start_document(document)?;
    /// # let ((), file) = startup.assemble(|_| Ok::<_, core::convert::Infallible>(()))?;
    ///
    /// let _adapter = SimFile::new(file, [(VirtualTime(2_000), None)]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Panics
    ///
    /// Propagates a panic from iterating over `edits`.
    pub fn new(
        file: BoundFile<Sim, R>,
        edits: impl IntoIterator<Item = (VirtualTime, Option<String>)>,
    ) -> Self {
        Self {
            file,
            edits: edits.into_iter().collect(),
        }
    }
}

impl<R> Adapter for SimFile<R>
where
    R: Routes,
    R::Update: Clone + std::fmt::Debug + Eq + 'static,
{
    type Ecosystem = Sim;
    type Command = ConfigCommand;
    type Outcome = FileOutcome<R::Update>;

    fn execute(&mut self, cmd: ConfigCommand, cx: &mut SimCx<Self::Outcome>) {
        if cmd == ConfigCommand::Watch {
            self.edits.sort_by_key(|(at, _)| *at);
            for (at, text) in self.edits.drain(..) {
                let document = Document::parse(text.as_deref());
                cx.schedule_at(at, FileOutcome(self.file.reload(document)));
            }
        }
    }
}
