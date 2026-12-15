//! Publishes typed Facts when the application's config file changes while Running.
//!
//! Load the bootstrap config with `ganzir-config` and pass each plugin its
//! initial values through its constructor. To enable live reloads, pair
//! [`file_plugin`] with the simulation or Tokio Adapter that owns the
//! assembled file. Add one instance per watched file.
//!
//! Implement [`Publish`] for the application's update type. List each live
//! Fact, [`TakesEffectOnRestart`], [`ConfigRejected`], [`ConfigWatchDegraded`]
//! and [`FileOutcome`]
//! in [`messages!`](ganzir_macros::messages). The plugin sends [`ConfigCommand::Watch`]
//! on [`Started`](ganzir::Started) and [`ConfigCommand::Unwatch`] on
//! [`Stopping`](ganzir::Stopping). A successful revision yields each
//! changed section's complete live values and each changed restart-only
//! key's location. A rejected revision leaves the previous values in
//! effect. Each distinct rejection is sent once until a revision succeeds.
//! Handle [`ConfigWatchDegraded`] using its reason and the Adapter's settings.
//! With periodic reads enabled in the Tokio Adapter, a filesystem watch failure
//! can delay edits until the next read and settling. Edits may need an instance
//! restart after a watch failure with polling disabled, or if the reload thread
//! cannot start or panics.
//!
//! # Examples
//!
//! Register a live section and read the values for that section after a reload.
//!
//! ```
//! use ganzir_config::{Document, config_section, typed::{TypedLoader, section}};
//! use ganzir_config_live::LiveConfig;
//! use ganzir_ecosystem_sim::Sim;
//!
//! struct Mirror;
//! config_section! {
//!     plugin Mirror;
//!     restart struct Startup {}
//!     live struct Settings { paused: bool => "paused" default = bool::default }
//! }
//!
//! let registration = section::<Mirror, _>("mirror", |section, values| {
//!     LiveConfig::<Mirror> { section, values }
//! });
//! let startup = TypedLoader::<Sim, _>::new(registration)?.start(None)?;
//! let ((), mut file) = startup.assemble(|_| Ok::<_, core::convert::Infallible>(()))?;
//! let changes = file.reload(Document::parse(Some("[mirror]\npaused = true")))
//!     .map_err(|reason| reason.to_string())?;
//! let paused = changes.live.first()
//!     .and_then(|update| update.values_for("mirror"))
//!     .map(|settings| settings.paused);
//! assert_eq!(paused, Some(true));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Features
//!
//! The optional `serde` feature adds encode-only `serde::Serialize`
//! for the protocol's Messages and Commands. For [`LiveConfig`],
//! the plugin's live values must implement
//! `serde::Serialize`. For [`FileOutcome`], the update enum implements it.

// design-basis:ganzir-config/live-config-contract
// https://github.com/nathaniel-may/ganzir/blob/v0.4.0/docs/design-basis/principles.md#admission
#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![deny(dead_code)]

extern crate alloc;

mod file;

pub use file::{FileLogic, FileOutcome, Publish, file_plugin};

use alloc::string::String;
use core::fmt;

use ganzir::{Fact, Kind, Message};
pub use ganzir_configurable::{LiveConfigurable, RejectReason, SectionName};

/// Reports a section's complete live values after an edit changes any of them.
///
/// The config plugin sends this Fact with the section's complete live
/// values after an accepted revision changes them. The initial values
/// come through the receiving plugin's constructor.
///
/// Any instance wired to handle this Fact can receive it for any section
/// of `P`. Bind the section name at construction and use
/// [`values_for`](Self::values_for) before replacing the current values.
/// Use the plugin name or the name the application gave the instance with
/// [`AppBuilder::add_plugin_as`](ganzir::AppBuilder::add_plugin_as).
///
/// # Examples
///
/// ```
/// # use ganzir_configurable::{Configurable, LiveConfigurable};
/// use ganzir_config_live::LiveConfig;
///
/// # #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
/// # struct MirrorLive { paused: bool }
/// struct Mirror {
///     /// The section bound at construction.
///     section: String,
///     paused: bool,
/// }
/// # impl Configurable for Mirror { type Config = (); }
/// # impl LiveConfigurable for Mirror { type Live = MirrorLive; }
///
/// impl Mirror {
///     fn on_live(&mut self, live: &LiveConfig<Mirror>) {
///         if let Some(values) = live.values_for(&self.section) {
///             self.paused = values.paused;
///         }
///     }
/// }
///
/// let mut fork = Mirror { section: "mirror-fork".into(), paused: false };
/// // Another instance's edit leaves this one as it was.
/// fork.on_live(&LiveConfig { section: "mirror".into(), values: MirrorLive { paused: true } });
/// assert!(!fork.paused);
/// fork.on_live(&LiveConfig { section: "mirror-fork".into(), values: MirrorLive { paused: true } });
/// assert!(fork.paused);
/// ```
pub struct LiveConfig<P: LiveConfigurable> {
    /// The section the values were read from, which tells two instances of
    /// one plugin apart.
    pub section: String,
    /// The plugin's live values, defaults filled in.
    pub values: P::Live,
}

impl<P: LiveConfigurable> LiveConfig<P> {
    /// Returns the live values when `section` matches the Fact's section name.
    ///
    /// Pass the section name the receiving plugin bound at construction.
    ///
    /// # Examples
    ///
    /// ```
    /// use ganzir_config_live::LiveConfig;
    /// # use ganzir_configurable::{Configurable, LiveConfigurable};
    /// # struct Mirror;
    /// # impl Configurable for Mirror { type Config = (); }
    /// # impl LiveConfigurable for Mirror { type Live = bool; }
    ///
    /// let update = LiveConfig::<Mirror> { section: "mirror-fork".into(), values: true };
    /// assert_eq!(update.values_for("mirror-fork"), Some(&true));
    /// assert_eq!(update.values_for("mirror"), None);
    /// ```
    pub fn values_for(&self, section: &str) -> Option<&P::Live> {
        (self.section == section).then_some(&self.values)
    }
}

// By hand rather than derived: a derive would also require `P` to be
// `Debug`, `Clone` and `Eq`, and `P` is only the plugin's name for its
// config.
impl<P: LiveConfigurable> fmt::Debug for LiveConfig<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveConfig")
            .field("section", &self.section)
            .field("values", &self.values)
            .finish()
    }
}
impl<P: LiveConfigurable> Clone for LiveConfig<P> {
    fn clone(&self) -> Self {
        Self {
            section: self.section.clone(),
            values: self.values.clone(),
        }
    }
}
impl<P: LiveConfigurable> PartialEq for LiveConfig<P> {
    fn eq(&self, other: &Self) -> bool {
        self.section == other.section && self.values == other.values
    }
}
impl<P: LiveConfigurable> Eq for LiveConfig<P> {}

#[cfg(feature = "serde")]
impl<P: LiveConfigurable> serde::Serialize for LiveConfig<P>
where
    P::Live: serde::Serialize,
{
    /// Encodes the registered section name and its complete live values.
    ///
    /// # Errors
    ///
    /// Returns an error from the serializer or from encoding the live values.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let mut state = serializer.serialize_struct("LiveConfig", 2)?;
        state.serialize_field("section", &self.section)?;
        state.serialize_field("values", &self.values)?;
        state.end()
    }
}

// `fact!` takes one concrete type; this is the same impl, generic over `P`.
impl<P: LiveConfigurable + 'static> Message for LiveConfig<P> {
    const NAME: &'static str = "LiveConfig";
    const KIND: Kind = Kind::Fact;
    type Paired = Self;
}
impl<P: LiveConfigurable + 'static> Fact for LiveConfig<P> {}

/// Reports a changed key whose value takes effect when the instance restarts.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct TakesEffectOnRestart {
    /// The section the key is in.
    pub section: String,
    /// The key, at the top level of its section.
    pub key: String,
}

/// Reports a rejected config file revision while the previous values stay in effect.
///
/// Each distinct reason is reported once until a revision loads successfully.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ConfigRejected {
    /// The typed reason, with structural locations where available.
    // design-basis:code-in-the-process-is-trusted
    pub reason: RejectReason,
}

/// Reports a filesystem watch failure or the loss of the reload thread.
///
/// The last accepted values stay in effect. With periodic reads enabled in
/// the Tokio Adapter, a watch failure can delay edits until the next read and
/// settling. With polling disabled, a watch failure may require a restart
/// to pick up edits. Failure to start the reload thread or a reload panic
/// ends reloading. Between Started and Stopping each plugin instance publishes
/// the first failure and reports a later loss of the reload thread once,
/// so the application can update its advice if periodic reads stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ConfigWatchDegraded {
    /// The failure reported by the Adapter.
    pub reason: ConfigWatchFailure,
}

/// Identifies why live config edits may no longer reach the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ConfigWatchFailure {
    /// The filesystem watch could not be registered.
    WatchStartFailed,
    /// The reload thread could not start.
    ReloadThreadStartFailed,
    /// The running watch reported an error and may still deliver later events.
    ///
    /// This includes a notification that the watched directory moved or was removed.
    WatchError,
    /// A panic during a reload terminated the reload thread.
    ReloadPanicked,
}

ganzir_macros::fact!(TakesEffectOnRestart, ConfigRejected, ConfigWatchDegraded);

/// Starts or stops the Adapter’s monitoring of the config file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ConfigCommand {
    /// Starts watching on [`ganzir::Started`] and reports revisions as [`FileOutcome`].
    ///
    /// Check for edits made since `main` loaded the startup revision.
    Watch,
    /// Stops watching on [`ganzir::Stopping`].
    Unwatch,
}
