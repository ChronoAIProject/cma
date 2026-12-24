//! Definitions that move to `cma-core-store`.

use super::*;

pub(in crate::store) enum DebtWriteOp {
    Insert(Document),
    UpdateMatchedOne { filter: Document, update: Document },
}
