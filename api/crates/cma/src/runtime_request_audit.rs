//! Serving AM startup coverage marker and tracing formatter wrapper for
//! outbound runtime request audit telemetry.
use std::fmt;

use layer3_adapter::runtime_request_audit::{STARTUP_MARKER, TARGET};
use tracing::{Event, Level, Subscriber};
#[cfg(test)]
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::{
    fmt::{format, FmtContext, FormatEvent, FormatFields},
    registry::LookupSpan,
    EnvFilter,
};

use crate::diagnostic_format;

/// Wraps the serving text formatter so the exact startup audit marker is
/// written as a bare ASCII line with no timestamp, level, target, or span
/// prefix, while all other events keep their existing format unchanged.
pub(crate) struct AuditMarkerFormat<F> {
    inner: F,
}

impl<S, N, F> FormatEvent<S, N> for AuditMarkerFormat<F>
where
    S: Subscriber + for<'lookup> LookupSpan<'lookup>,
    N: for<'writer> FormatFields<'writer> + 'static,
    F: FormatEvent<S, N>,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: format::Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        if is_startup_marker(event) {
            return writeln!(writer, "{STARTUP_MARKER}");
        }
        self.inner.format_event(ctx, writer, event)
    }
}

fn is_startup_marker(event: &Event<'_>) -> bool {
    if !event.is_root()
        || event.metadata().target() != TARGET
        || *event.metadata().level() != Level::INFO
    {
        return false;
    }
    struct MarkerVisitor {
        fields: usize,
        matched: bool,
    }
    impl tracing::field::Visit for MarkerVisitor {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
            self.fields += 1;
            if field.name() == "message" && format!("{value:?}") == STARTUP_MARKER {
                self.matched = true;
            }
        }

        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            self.fields += 1;
            if field.name() == "message" && value == STARTUP_MARKER {
                self.matched = true;
            }
        }
    }
    let mut visitor = MarkerVisitor {
        fields: 0,
        matched: false,
    };
    event.record(&mut visitor);
    visitor.fields == 1 && visitor.matched
}

pub(crate) fn serving_format() -> AuditMarkerFormat<diagnostic_format::PrivacyFormat<format::Format>>
{
    AuditMarkerFormat {
        inner: diagnostic_format::text(),
    }
}

pub(crate) fn init_tracing(default_filter: &str) {
    let filter =
        EnvFilter::try_from_env("RUST_LOG").unwrap_or_else(|_| EnvFilter::new(default_filter));
    tracing_subscriber::fmt()
        // Keep container text fields stable for the existing log sink's queries.
        .with_ansi(false)
        .with_env_filter(filter)
        .event_format(serving_format())
        .init();
}

/// Emit the literal ASCII coverage marker once on the serving startup path
/// only when outbound audit attempts are enabled at INFO under the active
/// serving log filter.
pub(crate) fn emit_started() {
    if tracing::enabled!(target: TARGET, Level::INFO) {
        tracing::info!(target: TARGET, parent: None, "{STARTUP_MARKER}");
    }
}

#[cfg(test)]
pub(crate) fn serving_subscriber<W>(filter: EnvFilter, writer: W) -> impl Subscriber
where
    W: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_env_filter(filter)
        .with_writer(writer)
        .event_format(serving_format())
        .finish()
}

#[cfg(test)]
#[path = "runtime_request_audit_tests.rs"]
pub(crate) mod tests;
