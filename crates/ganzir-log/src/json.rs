//! The JSON line: one object, keys in the order
//! `ts level seq cause plugin kind name rid of took_ms instance msg`.

use alloc::string::String;
use core::fmt::Write;

use crate::digest::Digests;
use crate::head::Head;
use crate::scalar::{self, Float};
use crate::time::write_time;
use crate::value::{Name, Payload, Value, rid_rule};

/// The object up to `msg`, left open: everything but `msg` and the closing
/// brace.
pub(crate) fn head(head: &Head<'_>, name: &Name, rid: Option<u64>) -> String {
    let mut out = String::with_capacity(160);
    out.push_str("{\"ts\":\"");
    write_time(&mut out, head.time_ms);
    out.push_str("\",\"level\":\"");
    out.push_str(head.level.word());
    out.push('"');
    if let Some(seq) = head.seq {
        let _ = write!(out, ",\"seq\":{seq}");
    }
    if let Some(cause) = head.cause {
        let _ = write!(out, ",\"cause\":{cause}");
    }
    if let Some(plugin) = head.plugin {
        let mut label = String::new();
        scalar::plugin_json(&mut label, plugin.order, plugin.name);
        out.push_str(",\"plugin\":");
        scalar::json_str(&mut out, &label);
    }
    out.push_str(",\"kind\":\"");
    out.push_str(head.kind.word());
    out.push('"');
    match name {
        Name::None => {}
        Name::Ident(name) => {
            out.push_str(",\"name\":");
            scalar::json_str(&mut out, name);
        }
        Name::Text(text) => {
            out.push_str(",\"name\":");
            scalar::json_str(&mut out, text);
        }
    }
    if let Some(rid) = rid {
        let _ = write!(out, ",\"rid\":{rid}");
    }
    if let Some(of) = head.of {
        let _ = write!(out, ",\"of\":{of}");
    }
    if let Some(took) = head.took_ms {
        let _ = write!(out, ",\"took_ms\":{took}");
    }
    if let Some(instance) = head.instance {
        let _ = write!(out, ",\"instance\":\"{instance}\"");
    }
    out
}

pub(crate) fn line(head: &Head<'_>, payload: &Payload, digests: &mut Digests<'_>) -> String {
    let body = payload.body();
    let (rid, drop_reply) = rid_rule(head.rid, body);
    let mut out = self::head(head, payload.name(), rid);
    let mut msg = Msg {
        out: &mut out,
        drop_reply,
        digests,
    };
    match body {
        Value::None => {}
        Value::Reply(_) if msg.drop_reply => {}
        Value::Map(entries) if !entries.iter().any(|(_, v)| msg.shown(v)) => {}
        Value::Map(_) => {
            msg.out.push_str(",\"msg\":");
            msg.value(body);
        }
        _ => {
            msg.out.push_str(",\"msg\":{\"value\":");
            msg.value(body);
            msg.out.push('}');
        }
    }
    out.push('}');
    out
}

struct Msg<'o, 'd, 'r> {
    out: &'o mut String,
    drop_reply: bool,
    digests: &'d mut Digests<'r>,
}

impl Msg<'_, '_, '_> {
    fn shown(&self, value: &Value) -> bool {
        !matches!(value, Value::None) && !(self.drop_reply && matches!(value, Value::Reply(_)))
    }

    fn value(&mut self, value: &Value) {
        match value {
            Value::None => self.out.push_str("null"),
            Value::Bool(b) => self.out.push_str(if *b { "true" } else { "false" }),
            Value::Int(n) => {
                let _ = write!(self.out, "{n}");
            }
            Value::UInt(n) => {
                let _ = write!(self.out, "{n}");
            }
            // The lone Reply is the RID; in a list it keeps its index.
            Value::Reply(_) if self.drop_reply => self.out.push_str("null"),
            Value::Reply(n) => {
                let _ = write!(self.out, "{n}");
            }
            Value::F32(x) => scalar::float(self.out, Float::F32(*x), true),
            Value::F64(x) => scalar::float(self.out, Float::F64(*x), true),
            Value::Str(s) | Value::Quoted(s) => match self.digests.apply(s) {
                Some(digest) => scalar::json_str(self.out, &digest),
                None => scalar::json_str(self.out, s),
            },
            Value::List(items) => {
                self.out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.out.push(',');
                    }
                    self.value(item);
                }
                self.out.push(']');
            }
            Value::Map(entries) => {
                self.out.push('{');
                let mut first = true;
                for (key, value) in entries {
                    if !self.shown(value) {
                        continue;
                    }
                    if !first {
                        self.out.push(',');
                    }
                    first = false;
                    scalar::json_str(self.out, key);
                    self.out.push(':');
                    self.value(value);
                }
                self.out.push('}');
            }
        }
    }
}
