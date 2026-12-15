//! Writes independently filtered destinations and tracks dropped lines per writer.

use std::io::Write;
use std::sync::Mutex;

use ganzir_log::{DigestOver, Head, Level, Payload, render, report_line};

use crate::{LevelHandle, OutputWriter};

pub(crate) struct Output {
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    levels: LevelHandle,
    pub(crate) has_file: bool,
    destinations: Mutex<Destinations>,
}

struct Destinations {
    stdout: Destination,
    file: Option<Destination>,
}

impl Output {
    pub(crate) fn new(
        clock: impl Fn() -> u64 + Send + Sync + 'static,
        stdout: OutputWriter,
        file: Option<OutputWriter>,
        digest_over: Option<usize>,
        levels: LevelHandle,
    ) -> Self {
        let has_file = file.is_some();
        Self {
            clock: Box::new(clock),
            levels,
            has_file,
            destinations: Mutex::new(Destinations {
                stdout: Destination::new(stdout, digest_over),
                file: file.map(|output| Destination::new(output, digest_over)),
            }),
        }
    }

    pub(crate) fn now_ms(&self) -> u64 {
        (self.clock)()
    }

    pub(crate) fn enabled(&self, level: Level) -> bool {
        let levels = self.levels.current();
        level >= Level::from(levels.level)
            || (self.has_file && level >= Level::from(levels.file_level))
    }

    pub(crate) fn write(&self, head: &Head<'_>, payload: &Payload) {
        let mut destinations = self
            .destinations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let levels = self.levels.current();
        destinations
            .stdout
            .write(head, payload, levels.level.into());
        if let Some(file) = &mut destinations.file {
            file.write(head, payload, levels.file_level.into());
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let destinations = self
            .destinations
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dropped = destinations
            .stdout
            .dropped
            .saturating_add(destinations.file.as_ref().map_or(0, |file| file.dropped));
        if dropped != 0 {
            let _ = writeln!(
                std::io::stderr().lock(),
                "ganzir log dropped {dropped} line(s)"
            );
        }
    }
}

struct Destination {
    format: ganzir_log::Format,
    writer: Box<dyn Write + Send>,
    digest: Option<DigestOver>,
    dropped: u64,
}

impl Destination {
    fn new((format, writer): OutputWriter, digest_over: Option<usize>) -> Self {
        Self {
            format,
            writer,
            digest: digest_over.map(DigestOver::new),
            dropped: 0,
        }
    }

    fn write(&mut self, head: &Head<'_>, payload: &Payload, threshold: Level) {
        if head.level < threshold {
            return;
        }
        let rendered = render(self.format, head, payload, self.digest.as_mut());
        let written = self.line(rendered.line);
        for report in rendered.reports {
            if written
                && Level::Info >= threshold
                && self.line(report_line(self.format, head, &report))
            {
                continue;
            }
            if let Some(digest) = &mut self.digest {
                digest.seen.remove(&report.digest);
            }
        }
    }

    fn line(&mut self, mut line: String) -> bool {
        line.push('\n');
        if self.writer.write_all(line.as_bytes()).is_err() {
            self.dropped = self.dropped.saturating_add(1);
            return false;
        }
        true
    }
}
