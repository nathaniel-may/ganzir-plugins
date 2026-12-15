//! A tracing event that repeats a field name renders one field for it,
//! with the last value recorded.

#![allow(clippy::expect_used, clippy::panic, reason = "tests")]

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use ganzir_log::{Format, LogLevels};
use ganzir_log_tokio::Logging;

/// A writer whose bytes the test reads back.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().expect("capture lock").clone()).expect("UTF-8 output")
    }
}

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .expect("capture lock")
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Emits one event that repeats `a`, and returns its line in `format`.
fn line(format: Format) -> String {
    let captured = Captured::default();
    let logging = Logging::with_outputs(
        LogLevels::default(),
        || 0,
        (format, Box::new(captured.clone())),
        None,
        None,
    );
    let _guard = logging.set_default();
    tracing::info!(b = 2, a = 1, a = 3, "repeated");
    captured.text()
}

#[test]
fn a_repeated_field_keeps_its_last_value() {
    assert_eq!(
        line(Format::Text),
        "1970-01-01T00:00:00.000Z I - - - ¶ \"repeated\" - a=3 b=2\n"
    );
    assert_eq!(
        line(Format::Json),
        "{\"ts\":\"1970-01-01T00:00:00.000Z\",\"level\":\"info\",\"kind\":\"log\",\"name\":\"repeated\",\"msg\":{\"a\":3,\"b\":2}}\n"
    );
}

/// Emits one event whose `message` repeats with the given values, and
/// returns its JSON line.
fn message_line(text_first: bool) -> String {
    let captured = Captured::default();
    let logging = Logging::with_outputs(
        LogLevels::default(),
        || 0,
        (Format::Json, Box::new(captured.clone())),
        None,
        None,
    );
    let _guard = logging.set_default();
    if text_first {
        tracing::info!(message = "earlier", message = 42, a = 1);
    } else {
        tracing::info!(message = 42, message = "later", a = 1);
    }
    captured.text()
}

#[test]
fn a_repeated_message_keeps_only_its_later_value() {
    assert_eq!(
        message_line(true),
        "{\"ts\":\"1970-01-01T00:00:00.000Z\",\"level\":\"info\",\"kind\":\"log\",\"name\":\"event\",\"msg\":{\"a\":1,\"message\":42}}\n"
    );
    assert_eq!(
        message_line(false),
        "{\"ts\":\"1970-01-01T00:00:00.000Z\",\"level\":\"info\",\"kind\":\"log\",\"name\":\"later\",\"msg\":{\"a\":1}}\n"
    );
}
