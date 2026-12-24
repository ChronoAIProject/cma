//! Definitions that move to `cma-operation-runner`.

pub(in super::super) const LIVE_STATUSES: &[&str] =
    &["starting", "ready", "working", "waiting_approval", "paused"];
