//! Definitions that move to `cma-sandbox-ops`.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnbindFailure {
    Retry(AttemptError),
    Permanent(AttemptError),
    CustodyLost,
    VersionConflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) enum ConnectionCustody {
    Exclusive,
    Shared,
}

/// The claim owner supplies this from verified original binding custody. A
/// Gateway 404 is intentionally ambiguous about the existence of foreign data.
pub(crate) struct QualifiedUnbind<'a> {
    pub target: &'a UnbindTarget,
    pub connection: ConnectionCustody,
    /// An independently verified revision of the same owner and binding after
    /// the Gateway refused the recorded version. Unknown delivery keeps it absent.
    pub requalified: Option<&'a UnbindTarget>,
}

pub(in super::super) fn valid_channel(channel: &str, version: u64) -> bool {
    valid_id(channel, 512) && version > 0
}

pub(super) fn valid_id(value: &str, maximum: usize) -> bool {
    !value.is_empty()
        && value.len() <= maximum
        && value.trim() == value
        && !matches!(value, "." | "..")
        && !value.chars().any(char::is_control)
}
