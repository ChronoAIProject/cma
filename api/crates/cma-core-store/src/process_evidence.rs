//! Process attribution and clocks for committed-edge evidence events.
//!
//! Every such event names the serving Pod, its Kubernetes UID and this
//! process's incarnation, and stamps the edge on the wall clock and on a
//! monotonic clock whose values compare only within one incarnation. The
//! qualification control socket answers with the same identity, so a held
//! operation and the events it later commits join on one process.
use std::{
    sync::OnceLock,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use mongodb::bson::DateTime;

/// The Agent Manager process that observed an edge.
#[derive(Debug)]
pub struct ProcessIdentity {
    pub pod: String,
    /// Absent unless the deployment supplies a valid UID; no join accepts it then.
    pub pod_uid: Option<String>,
    /// Distinguishes this process from an earlier one in the same Pod.
    pub incarnation: String,
}

impl ProcessIdentity {
    // formal: no decision — Read the process identity once; the UUID parser drops an invalid Pod UID.
    fn from_env() -> Self {
        Self {
            pod: std::env::var("HOSTNAME").unwrap_or_else(|_| "unknown".to_owned()),
            pod_uid: std::env::var("CHRONO_AM_POD_UID")
                .ok()
                .filter(|uid| uuid::Uuid::parse_str(uid).is_ok()),
            incarnation: uuid::Uuid::new_v4().to_string(),
        }
    }

    /// The Pod UID as an event field; empty when the deployment supplied none.
    // formal: no decision — Render an absent Pod UID as an empty field.
    pub fn pod_uid(&self) -> &str {
        self.pod_uid.as_deref().unwrap_or_default()
    }
}

static PROCESS: OnceLock<ProcessIdentity> = OnceLock::new();
static ORIGIN: OnceLock<Instant> = OnceLock::new();

/// This process's identity, fixed on first use.
// formal: no decision — Fix the identity of this process on first use.
pub fn process() -> &'static ProcessIdentity {
    PROCESS.get_or_init(ProcessIdentity::from_env)
}

/// Fix the identity and the monotonic origin before the first event.
// formal: no decision — Fix the identity and the monotonic origin.
pub fn initialize() {
    let _ = process();
    let _ = ORIGIN.get_or_init(Instant::now);
}

/// One observed instant on the wall clock and on this process's monotonic clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// Unix milliseconds.
    pub at_ms: i64,
    /// Nanoseconds since this process's monotonic origin.
    pub mono_ns: u64,
}

impl Stamp {
    // formal: no decision — Read both clocks and keep the nearest representable value.
    pub fn now() -> Self {
        let origin = *ORIGIN.get_or_init(Instant::now);
        let mono_ns = u64::try_from(origin.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            });
        Self { at_ms, mono_ns }
    }

    /// The wall instant in RFC 3339 UTC.
    // formal: no decision — Render the wall instant.
    pub fn utc(&self) -> String {
        utc(self.at_ms)
    }
}

/// Unix milliseconds in RFC 3339 UTC; empty if the instant is unrepresentable.
// formal: no decision — Render Unix milliseconds with the driver's own formatter.
pub fn utc(at_ms: i64) -> String {
    DateTime::from_millis(at_ms)
        .try_to_rfc3339_string()
        .unwrap_or_default()
}

/// The winning attempt of one storage transaction: its successful start and
/// its confirmed commit. A failed or retried attempt supplies neither bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TxnWindow {
    pub started: Stamp,
    pub committed: Stamp,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_order_on_the_monotonic_clock_and_render_utc() {
        initialize();
        let first = Stamp::now();
        let second = Stamp::now();
        assert!(second.mono_ns >= first.mono_ns);
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert!(first.utc().ends_with('Z'));
        assert!(!process().incarnation.is_empty());
        assert!(std::ptr::eq(process(), process()));
    }
}
