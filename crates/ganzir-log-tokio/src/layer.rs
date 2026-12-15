//! Routes tracing events to their instance output or the default output.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use ganzir_log::{Head, Kind, Level, Payload, PluginRef, Value};
use ganzir_run::InstanceId;
use tracing::field::{Field, Visit};
use tracing::subscriber::Interest;
use tracing::{Event, Metadata, Subscriber, span};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::registry::LookupSpan;

use crate::levels::{LevelHandle, rebuilding_interest};
use crate::output::Output;

pub(crate) struct Routing {
    pub(crate) default: Arc<Output>,
    pub(crate) instances: Mutex<HashMap<InstanceId, Arc<Registration>>>,
    pub(crate) levels: LevelHandle,
}

pub(crate) struct Registration {
    pub(crate) output: Arc<Output>,
    pub(crate) roster: HashMap<usize, String>,
}

pub(crate) struct LogLayer {
    pub(crate) routing: Arc<Routing>,
}

fn level_of(meta: &Metadata<'_>) -> Level {
    match *meta.level() {
        tracing::Level::TRACE => Level::Trace,
        tracing::Level::DEBUG => Level::Debug,
        tracing::Level::INFO => Level::Info,
        tracing::Level::WARN => Level::Warn,
        tracing::Level::ERROR => Level::Error,
    }
}

enum Tag {
    Instance(InstanceId),
    Plugin(usize),
}

fn is_tag(metadata: &Metadata<'_>) -> bool {
    metadata.is_span()
        && matches!(
            (metadata.target(), metadata.name()),
            ("ganzir::runtime", "instance") | ("ganzir::ecosystem", "adapter")
        )
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for LogLayer {
    fn register_callsite(&self, meta: &'static Metadata<'static>) -> Interest {
        let level = level_of(meta);
        if is_tag(meta) || level == Level::Error {
            Interest::always()
        } else if level == Level::Trace {
            Interest::never()
        } else if !rebuilding_interest() {
            Interest::sometimes()
        } else if self.routing.levels.enabled(level) {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn enabled(&self, meta: &Metadata<'_>, _: Context<'_, S>) -> bool {
        is_tag(meta) || self.routing.levels.enabled(level_of(meta))
    }

    fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
        if is_tag(attrs.metadata())
            && let Some(span) = ctx.span(id)
        {
            let mut tags = TagVisitor { tag: None };
            attrs.record(&mut tags);
            if let Some(tag) = tags.tag {
                span.extensions_mut().insert(tag);
            }
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let mut plugin = None;
        let mut instance = None;
        if let Some(scope) = ctx.event_scope(event) {
            for span in scope {
                match span.extensions().get::<Tag>() {
                    Some(Tag::Instance(id)) => {
                        instance = Some(*id);
                        break;
                    }
                    Some(Tag::Plugin(order)) if plugin.is_none() => plugin = Some(*order),
                    _ => {}
                }
            }
        }

        let registration = if let Some(id) = instance {
            let table = self
                .routing
                .instances
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(entry) = table.get(&id) else {
                return;
            };
            Some(Arc::clone(entry))
        } else {
            None
        };
        let (output, plugin) =
            registration
                .as_ref()
                .map_or((&*self.routing.default, None), |entry| {
                    let plugin = plugin.and_then(|order| {
                        entry
                            .roster
                            .get(&order)
                            .map(|name| PluginRef { order, name })
                    });
                    (&*entry.output, plugin)
                });

        let level = level_of(event.metadata());
        if !output.enabled(level) {
            return;
        }
        let mut visitor = EventFields::default();
        event.record(&mut visitor);
        let payload = visitor.into_payload();
        let head = Head {
            plugin,
            instance,
            ..Head::new(output.now_ms(), level, Kind::Log)
        };
        output.write(&head, &payload);
    }
}

struct TagVisitor {
    tag: Option<Tag>,
}

impl Visit for TagVisitor {
    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "plugin"
            && let Ok(order) = usize::try_from(value)
        {
            self.tag = Some(Tag::Plugin(order));
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "instance"
            && let Ok(id) = format!("{value:?}").parse()
        {
            self.tag = Some(Tag::Instance(InstanceId::from_uuid(id)));
        }
    }
}

#[derive(Default)]
struct EventFields {
    fields: BTreeMap<String, Value>,
}

impl EventFields {
    /// Records a field. An event that repeats a field name keeps the last
    /// value recorded. `message` is recorded like any other field, so its
    /// repeats resolve the same way.
    fn field(&mut self, field: &Field, value: Value) {
        self.fields.insert(field.name().into(), value);
    }

    fn text(&mut self, field: &Field, text: String, formatted: bool) {
        self.field(
            field,
            if formatted {
                Value::Quoted(text)
            } else {
                Value::Str(text)
            },
        );
    }

    /// The adapter line: a text `message` leaves the fields and becomes
    /// the line's name. Any other `message` stays a field, and the name is
    /// `event`.
    fn into_payload(mut self) -> Payload {
        match self.fields.remove("message") {
            Some(Value::Str(text) | Value::Quoted(text)) => {
                Payload::adapter_line(text, self.fields)
            }
            other => {
                if let Some(value) = other {
                    self.fields.insert("message".into(), value);
                }
                Payload::adapter_line("event", self.fields)
            }
        }
    }
}

impl Visit for EventFields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.text(field, value.to_owned(), false);
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.text(field, format!("{value:?}"), true);
    }

    fn record_error(&mut self, field: &Field, value: &(dyn std::error::Error + 'static)) {
        self.text(field, value.to_string(), true);
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.field(field, Value::Bool(value));
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.record_i128(field, value.into());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.record_u128(field, value.into());
    }

    fn record_i128(&mut self, field: &Field, value: i128) {
        self.field(field, Value::Int(value));
    }

    fn record_u128(&mut self, field: &Field, value: u128) {
        self.field(field, Value::UInt(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.field(field, Value::F64(value));
    }

    fn record_bytes(&mut self, field: &Field, value: &[u8]) {
        self.field(
            field,
            Value::List(value.iter().map(|&byte| Value::UInt(byte.into())).collect()),
        );
    }
}
