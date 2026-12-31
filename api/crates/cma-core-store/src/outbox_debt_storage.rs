//! BSON evidence and writes supplied to the outbox retirement transaction.

use std::collections::BTreeSet;

use mongodb::bson::Document;

/// Prefetched retirement evidence from the caller's transaction.
#[derive(Clone, Copy, Default)]
pub struct RetireDebtPlanContext<'a> {
    pub parent: Option<&'a Document>,
    pub guard_row: Option<&'a Document>,
    pub known_debt_ids: Option<&'a BTreeSet<String>>,
}

/// One BSON write prepared for the existing ordered retirement batch.
pub enum DebtWriteOp {
    Insert(Document),
    UpdateMatchedOne { filter: Document, update: Document },
}

/// A durable outbox write refusal or the original MongoDB error.
#[derive(Debug, thiserror::Error)]
pub enum WriterError {
    #[error("outbox identity or payload is invalid: {0}")]
    Invalid(&'static str),
    #[error("outbox origin fence changed")]
    StaleFence,
    #[error("outbox origin or phase was superseded")]
    Superseded,
    #[error("exact outbox row is missing")]
    Missing,
    #[error("outbox immutable identity conflicts with the existing row")]
    DuplicateConflict,
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
}
