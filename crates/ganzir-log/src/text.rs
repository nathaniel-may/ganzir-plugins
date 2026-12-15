//! The text line: `TIME LEVEL SEQ CAUSE PLUGIN GLYPH NAME RID`, then the
//! tail.

use alloc::string::String;
use core::fmt::Write;

use crate::digest::Digests;
use crate::head::Head;
use crate::scalar::{self, Float};
use crate::time::write_time;
use crate::value::{Name, Payload, Value, rid_rule};

/// The eight head fields, with `rid` already decided.
pub(crate) fn head(head: &Head<'_>, name: &Name, rid: Option<u64>) -> String {
    let mut out = String::with_capacity(96);
    write_time(&mut out, head.time_ms);
    out.push(' ');
    out.push(head.level.letter());
    match head.seq {
        Some(seq) => {
            let _ = write!(out, " #{seq}");
        }
        None => out.push_str(" -"),
    }
    match head.cause {
        Some(cause) => {
            let _ = write!(out, " {cause}");
        }
        None => out.push_str(" -"),
    }
    out.push(' ');
    match head.plugin {
        Some(plugin) => scalar::plugin(&mut out, plugin.order, plugin.name),
        None => out.push('-'),
    }
    out.push(' ');
    out.push(head.kind.glyph());
    out.push(' ');
    match name {
        Name::None => out.push('-'),
        Name::Ident(name) => scalar::text_str(&mut out, name),
        Name::Text(text) => scalar::json_str(&mut out, text),
    }
    match rid {
        Some(rid) => {
            let _ = write!(out, " r{rid}");
        }
        None => out.push_str(" -"),
    }
    out
}

pub(crate) fn line(head: &Head<'_>, payload: &Payload, digests: &mut Digests<'_>) -> String {
    let body = payload.body();
    let (rid, drop_reply) = rid_rule(head.rid, body);
    let mut out = self::head(head, payload.name(), rid);
    if let Some(of) = head.of {
        let _ = write!(out, " of={of}");
    }
    if let Some(took) = head.took_ms {
        let _ = write!(out, " took={took}ms");
    }
    let mut tail = Tail {
        out: &mut out,
        path: String::new(),
        drop_reply,
        digests,
    };
    match body {
        Value::None => {}
        Value::Reply(_) if drop_reply => {}
        Value::Map(_) => tail.value(body),
        _ => {
            tail.path.push_str("value");
            tail.value(body);
        }
    }
    out
}

struct Tail<'o, 'd, 'r> {
    out: &'o mut String,
    path: String,
    drop_reply: bool,
    digests: &'d mut Digests<'r>,
}

impl Tail<'_, '_, '_> {
    fn pair(&mut self) {
        self.out.push(' ');
        self.out.push_str(&self.path);
        self.out.push('=');
    }

    fn shown(&self, value: &Value) -> bool {
        !matches!(value, Value::None) && !(self.drop_reply && matches!(value, Value::Reply(_)))
    }

    fn value(&mut self, value: &Value) {
        match value {
            Value::Map(entries) => {
                if !entries.iter().any(|(_, v)| self.shown(v)) {
                    if !self.path.is_empty() {
                        self.pair();
                        self.out.push_str("{}");
                    }
                    return;
                }
                for (key, value) in entries {
                    if !self.shown(value) {
                        continue;
                    }
                    let len = self.path.len();
                    if !self.path.is_empty() {
                        self.path.push('.');
                    }
                    scalar::segment(&mut self.path, key);
                    self.value(value);
                    self.path.truncate(len);
                }
            }
            Value::List(items) if items.iter().all(is_scalar) => {
                self.pair();
                self.out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.out.push(',');
                    }
                    self.scalar(item);
                }
                self.out.push(']');
            }
            Value::List(items) => {
                for (i, item) in items.iter().enumerate() {
                    let len = self.path.len();
                    let _ = write!(self.path, ".{i}");
                    self.value(item);
                    self.path.truncate(len);
                }
            }
            scalar => {
                self.pair();
                self.scalar(scalar);
            }
        }
    }

    fn scalar(&mut self, value: &Value) {
        let out = &mut *self.out;
        match value {
            Value::None => out.push('-'),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Int(n) => {
                let _ = write!(out, "{n}");
            }
            Value::UInt(n) => {
                let _ = write!(out, "{n}");
            }
            // The lone Reply is the RID; in a list it keeps its index.
            Value::Reply(_) if self.drop_reply => out.push('-'),
            Value::Reply(n) => {
                let _ = write!(out, "{n}");
            }
            Value::F32(x) => scalar::float(out, Float::F32(*x), false),
            Value::F64(x) => scalar::float(out, Float::F64(*x), false),
            Value::Str(s) | Value::Quoted(s) => match self.digests.apply(s) {
                Some(digest) => out.push_str(&digest),
                None if matches!(value, Value::Quoted(_)) => scalar::json_str(out, s),
                None => scalar::text_str(out, s),
            },
            // Not scalars; `value` never passes them here.
            Value::List(_) | Value::Map(_) => {}
        }
    }
}

pub(crate) fn is_scalar(value: &Value) -> bool {
    !matches!(value, Value::List(_) | Value::Map(_))
}
