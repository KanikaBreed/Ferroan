// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fmt::Write as _;

use tracing::Subscriber;
use tracing::field::{Field, Visit};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

use crate::Hub;
use crate::otlp::{LogRecord, SpanRecord};
use crate::redact::{self, MAX_RECORD_BYTES, OMISSION};

pub(crate) struct LogLayer {
    pub(crate) hub: std::sync::Arc<Hub>,
}

#[derive(Clone)]
pub(crate) struct SpanMark {
    pub(crate) trace_id: String,
    pub(crate) span_id: String,
    pub(crate) start_nano: u64,
    pub(crate) agent_id: Option<String>,
}

impl<S> Layer<S> for LogLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        id: &tracing::Id,
        ctx: Context<'_, S>,
    ) {
        if attrs.metadata().name() != "login" {
            return;
        }
        if !self
            .hub
            .allows(attrs.metadata().target(), attrs.metadata().level())
        {
            return;
        }
        let mut fields = EventFields::default();
        attrs.record(&mut fields);
        let now = crate::timefmt::stamp(std::time::SystemTime::now());
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(SpanMark {
                trace_id: new_id(16),
                span_id: new_id(8),
                start_nano: now.unix_nano,
                agent_id: fields.agent_id,
            });
        }
    }

    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        if !self
            .hub
            .allows(event.metadata().target(), event.metadata().level())
        {
            return;
        }
        let mut fields = EventFields::default();
        event.record(&mut fields);
        let mut trace_id = None;
        let mut span_id = None;
        if fields.agent_id.is_none() {
            if let Some(span) = ctx.lookup_current()
                && let Some(mark) = span.extensions().get::<SpanMark>()
            {
                fields.agent_id.clone_from(&mark.agent_id);
                trace_id = Some(mark.trace_id.clone());
                span_id = Some(mark.span_id.clone());
            }
        } else if let Some(span) = ctx.lookup_current()
            && let Some(mark) = span.extensions().get::<SpanMark>()
        {
            trace_id = Some(mark.trace_id.clone());
            span_id = Some(mark.span_id.clone());
        }
        self.hub.emit(
            event.metadata().level(),
            event.metadata().target(),
            crate::Emitted {
                message: &fields.message,
                fields: &fields.fields,
                agent_id: fields.agent_id.as_deref(),
                trace_id: trace_id.as_deref(),
                span_id: span_id.as_deref(),
            },
        );
    }

    fn on_close(&self, id: tracing::Id, ctx: Context<'_, S>) {
        let Some(span) = ctx.span(&id) else {
            return;
        };
        let Some(mark) = span.extensions().get::<SpanMark>().cloned() else {
            return;
        };
        let end = crate::timefmt::stamp(std::time::SystemTime::now()).unix_nano;
        self.hub.export_span(SpanRecord {
            name: "login".to_owned(),
            trace_id: mark.trace_id.clone(),
            span_id: mark.span_id.clone(),
            start_nano: mark.start_nano,
            end_nano: end,
            agent_id: mark.agent_id.clone(),
        });
        let body = format!("trace span=login trace_id={}", mark.trace_id);
        self.hub.export_log(LogRecord {
            unix_nano: end,
            severity_number: 9,
            severity_text: "INFO".to_owned(),
            body: crate::redact::redact(&body),
            target: "ferroan_log".to_owned(),
            agent_id: mark.agent_id,
            trace_id: Some(mark.trace_id),
            span_id: Some(mark.span_id),
        });
    }
}

#[derive(Default)]
struct EventFields {
    message: String,
    agent_id: Option<String>,
    fields: Vec<(String, String)>,
    used: usize,
}

struct Cap<'a> {
    buf: &'a mut String,
    room: usize,
    over: bool,
}

impl std::fmt::Write for Cap<'_> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        if self.over || self.buf.len().saturating_add(text.len()) > self.room {
            self.over = true;
            self.buf.clear();
            return Err(std::fmt::Error);
        }
        self.buf.push_str(text);
        Ok(())
    }
}

impl Visit for EventFields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let room = MAX_RECORD_BYTES.saturating_sub(self.used);
        let mut text = String::new();
        let mut cap = Cap {
            buf: &mut text,
            room,
            over: false,
        };
        let wrote = write!(&mut cap, "{value:?}");
        if cap.over || wrote.is_err() {
            self.omit(
                field.name(),
                self.used.saturating_add(room).saturating_add(1),
            );
            return;
        }
        self.record_str(field, &text);
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        let next = self.used.saturating_add(value.len());
        if next > MAX_RECORD_BYTES {
            self.omit(field.name(), next);
            return;
        }
        self.store(field.name(), value);
    }
}

impl EventFields {
    fn store(&mut self, name: &str, value: &str) {
        self.used = self.used.saturating_add(value.len());
        if name == "message" {
            self.message = value.to_owned();
        } else if name == "agent_id" {
            self.agent_id = Some(value.to_owned());
        } else {
            self.fields.push((name.to_owned(), value.to_owned()));
        }
    }

    fn omit(&mut self, name: &str, observed: usize) {
        redact::note_record_bytes(observed);
        self.used = self.used.saturating_add(OMISSION.len());
        if name == "message" {
            self.message = OMISSION.to_owned();
        } else if name == "agent_id" {
            self.agent_id = Some(OMISSION.to_owned());
        } else {
            self.fields.push((name.to_owned(), OMISSION.to_owned()));
        }
    }
}

/// The first `bytes * 2` characters of a fresh v4 UUID in simple form.
///
/// `bytes` is a fixed caller width: the login-span lines above pass 16 for
/// the trace id and 8 for the span id, each at most one UUID. The function
/// is private to this module; no packet, HTTP body, LLSD value, database
/// row, archive member, configuration value or script string chooses it.
fn new_id(bytes: usize) -> String {
    debug_assert!(bytes <= 16);
    let raw = uuid::Uuid::new_v4();
    let hex = raw.simple().to_string();
    hex.chars().take(bytes * 2).collect()
}

#[cfg(test)]
mod tests {
    use super::new_id;

    /// The finding byte `94` read the way the generator did: `sel = 0x94 % 10
    /// = 8` gives `n = (usize::MAX / 2) + 1`, and `n * 2` leaves `usize`. The
    /// generated test called the private `new_id` from inside the crate. The
    /// only callers pass the fixed widths 16 and 8.
    #[test]
    fn f110_new_id_take() {
        let byte = 0x94u8;
        let sel = byte as usize % 10;
        assert_eq!(sel, 8);
        let n = (usize::MAX / 2) + 1;
        // The caller widths still truncate a fresh id to lowercase hex.
        for (bytes, chars) in [(16usize, 32usize), (8, 16)] {
            let id = new_id(bytes);
            assert_eq!(id.len(), chars);
            assert!(
                id.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            );
        }
        // The private call with the finding's width still trips the invariant
        // where the multiply is checked. A plain release build wraps and is
        // not run here.
        #[cfg(debug_assertions)]
        assert!(
            std::panic::catch_unwind(|| {
                let _ = new_id(n);
                let _ = new_id(n.saturating_mul(2));
            })
            .is_err()
        );
    }
}
