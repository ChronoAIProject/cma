//! Bind the stored envelope verifier to the existing BSON and origin decoders.

use crate::store::outbox_debts::DebtOriginExt as _;
use super::settlement::{fence, native_origin};
use super::worker::kind;
use super::{
    integer, optional_integer, status, string, CompensationDebtKind, Document, WriterError,
};
use cma_sandbox_ops::outbox_stored_identity::{self, StoredDebtIdentityPort};

#[cfg(test)]
#[path = "stored_identity_tests.rs"]
mod tests;

// formal: no decision — Forward the original row to Sandbox Ops with its existing document readers.
pub(in crate::store) fn verify_stored_identity(row: &Document) -> Result<(), WriterError> {
    outbox_stored_identity::verify_stored_identity(&StoredDebtIdentity(row))
}

struct StoredDebtIdentity<'a>(&'a Document);

impl StoredDebtIdentityPort for StoredDebtIdentity<'_> {
    type Error = WriterError;

    // formal: no decision — Read the requested field with the original BSON text decoder.
    fn text(&self, field: &'static str) -> Result<&str, WriterError> {
        string(self.0, field)
    }

    // formal: no decision — Read the requested field with the original BSON integer decoder.
    fn integer(&self, field: &'static str) -> Result<i64, WriterError> {
        integer(self.0, field)
    }

    // formal: no decision — Read the requested field with the original optional integer decoder.
    fn optional_integer(&self, field: &'static str) -> Result<Option<i64>, WriterError> {
        optional_integer(self.0, field)
    }

    // formal: no decision — Read the kind using the existing stored kind decoder.
    fn kind(&self) -> Result<CompensationDebtKind, WriterError> {
        kind(self.0)
    }

    // formal: no decision — Read the original stored fence.
    fn fence(&self) -> Result<u64, WriterError> {
        fence(self.0)
    }

    // formal: no decision — Run the existing supplemental retirement decoder on the original row.
    fn supplemental_key(&self) -> Result<Option<String>, WriterError> {
        crate::store::account_erasure::retirement_deferral::supplemental_debt_key(self.0)
    }

    // formal: no decision — Forward the observed origin's existing debt key for the same kind.
    fn native_key(&self, kind: CompensationDebtKind) -> Result<Option<String>, WriterError> {
        Ok(native_origin(self.0)?.map(|origin| origin.debt_key(kind)))
    }

    // formal: no decision — Derive the historical key with the original migration function.
    fn historical_key(&self, sandbox: &str, kind: CompensationDebtKind, fence: u64) -> String {
        cma_service_migrations::atomic_lifecycle::debt_key(sandbox, kind.as_str(), fence)
    }

    // formal: no decision — Keep the original status decoder's refusal.
    fn status(&self) -> Result<(), WriterError> {
        status(self.0).map(|_| ())
    }

    // formal: no decision — Return the original fixed envelope refusal.
    fn invalid_envelope(&self) -> WriterError {
        WriterError::Invalid("stored debt envelope")
    }
}
