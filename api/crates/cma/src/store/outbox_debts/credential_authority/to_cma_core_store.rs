//! Definitions that move to `cma-core-store`.

use super::*;

/// In-transaction prefetched retirement state reused to skip redundant reads
/// during debt publication while running identical validation checks.
#[derive(Clone, Copy, Default)]
pub(crate) struct RetireDebtContext<'a> {
    pub parent: Option<&'a Document>,
    pub guard_row: Option<&'a Document>,
    pub known_debt_ids: Option<&'a BTreeSet<String>>,
}
