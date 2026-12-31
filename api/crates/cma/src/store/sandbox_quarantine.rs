//! Hold damaged retained Sandboxes with the parts that still live in this crate.

use layer2_core::sandbox::Sandbox;
use mongodb::{bson::Document, Collection};

use super::account_erasure::sandbox_claims;
use crate::startup::Dependency;
use cma_core_store::sandbox_quarantine::QuarantineParts;
pub(super) use cma_core_store::sandbox_quarantine::{contains, exclude, FIELD};

const PARTS: QuarantineParts = QuarantineParts {
    read_sandbox: super::sandboxes::read_sandbox,
    claim_field: sandbox_claims::FIELD,
    without_claim: sandbox_claims::without_claim,
    log_held_document: super::schema::log_held_document,
    report_failure: |error, ambiguous_write| {
        Dependency::observe_bounded_startup_io(error, ambiguous_write);
    },
    report_contention: || Dependency::record_startup_io(true),
};

pub(super) async fn retained(
    rows: &Collection<Document>,
    row: Document,
) -> Result<Option<Sandbox>, String> {
    cma_core_store::sandbox_quarantine::retained(rows, row, PARTS).await
}
