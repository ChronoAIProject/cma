//! Definitions that move to `cma-core-store`.

use super::*;

pub(in crate::store) enum UsageStateWrite {
    Insert(Document),
    Replace {
        filter: Document,
        document: Document,
    },
}
