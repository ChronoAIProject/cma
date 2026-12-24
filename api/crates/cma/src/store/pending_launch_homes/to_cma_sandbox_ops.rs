//! Definitions that move to `cma-sandbox-ops`.

use super::*;

#[derive(Debug, Default)]
pub(crate) struct SweepReport {
    pub scanned: u64,
    pub released: u64,
    pub missing_launches: u64,
    pub next: Option<Document>,
}
