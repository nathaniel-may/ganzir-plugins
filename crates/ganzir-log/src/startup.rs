//! The two lines a log writes when an instance starts: the run line, then
//! the roster line.

use alloc::string::String;
use core::fmt::Write;

use ganzir_run::InstanceId;

use crate::format::Format;
use crate::head::{Head, Kind, Level, PluginRef};
use crate::value::Name;
use crate::{json, scalar, text};

/// Identifies the log schema in the `log-format` field of [`run_line`].
///
/// Use this version to select the parser for the text head, glyphs, tail
/// rules and JSON records.
pub const LOG_FORMAT: u32 = 2;

fn startup_head(time_ms: u64, instance: InstanceId) -> Head<'static> {
    Head {
        instance: Some(instance),
        ..Head::new(time_ms, Level::Info, Kind::Log)
    }
}

/// Renders the first startup record with the instance id and [`LOG_FORMAT`].
///
/// The record uses `time_ms` as its Unix timestamp in milliseconds, info
/// as its level and `"run"` as its name. It has no trailing newline.
///
/// # Examples
///
/// ```
/// use ganzir_log::{Format, run_line};
/// use ganzir_run::InstanceId;
///
/// let instance = InstanceId::from_seed(7);
/// assert_eq!(
///     run_line(Format::Text, 0, instance),
///     format!("1970-01-01T00:00:00.000Z I - - - ¶ \"run\" - instance={instance} log-format=2"),
/// );
/// ```
pub fn run_line(format: Format, time_ms: u64, instance: InstanceId) -> String {
    let head = startup_head(time_ms, instance);
    let name = Name::Text("run".into());
    match format {
        Format::Text => {
            let mut out = text::head(&head, &name, None);
            let _ = write!(out, " instance={instance} log-format={LOG_FORMAT}");
            out
        }
        Format::Json => {
            let mut out = json::head(&head, &name, None);
            let _ = write!(
                out,
                ",\"msg\":{{\"instance\":\"{instance}\",\"log-format\":{LOG_FORMAT}}}}}"
            );
            out
        }
    }
}

/// Renders the plugin roster as the second startup record.
///
/// The info record has kind `log`, name `"roster"`, and a tail such as
/// `plugins=[0:time,1:demo]` with the order and name of each plugin. A name that isn't
/// bare is JSON-quoted after the colon in text (`3:"my plugin"`). In JSON
/// each entry is a string holding the raw name (`"3:my plugin"`). The
/// entries retain the requested order and the line has no trailing newline.
///
/// # Examples
///
/// ```
/// use ganzir_log::{Format, PluginRef, roster_line};
/// use ganzir_run::InstanceId;
///
/// let plugins = [PluginRef { order: 0, name: "time" }];
/// let line = roster_line(Format::Text, 1, InstanceId::from_seed(7), &plugins);
/// assert!(line.ends_with("plugins=[0:time]"));
/// ```
pub fn roster_line(
    format: Format,
    time_ms: u64,
    instance: InstanceId,
    plugins: &[PluginRef<'_>],
) -> String {
    let head = startup_head(time_ms, instance);
    let name = Name::Text("roster".into());
    match format {
        Format::Text => {
            let mut out = text::head(&head, &name, None);
            out.push_str(" plugins=[");
            for (i, plugin) in plugins.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                scalar::plugin(&mut out, plugin.order, plugin.name);
            }
            out.push(']');
            out
        }
        Format::Json => {
            let mut out = json::head(&head, &name, None);
            out.push_str(",\"msg\":{\"plugins\":[");
            let mut label = String::new();
            for (i, plugin) in plugins.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                label.clear();
                scalar::plugin_json(&mut label, plugin.order, plugin.name);
                scalar::json_str(&mut out, &label);
            }
            out.push_str("]}}");
            out
        }
    }
}
