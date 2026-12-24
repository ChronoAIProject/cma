//! Definitions that move to `cma-core-store`.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum WorkKind {
    Sandbox = 0,
    Workspace = 1,
    Agent = 2,
    Outbox = 3,
    WarmPool = 4,
    PreparedBuffer = 5,
}
