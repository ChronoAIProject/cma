//! Bind the stored envelope verifier to the existing BSON and origin decoders.

use bson::Document;
use cma_core_store::outbox_debt_storage::WriterError;
use cma_types::CompensationDebtKind;

use super::fields::{integer, optional_integer, status, string};
use super::identity::DebtOriginExt as _;
use super::{fence, kind, native_origin};
use crate::outbox_stored_identity::{self, StoredDebtIdentityPort};

/// Two checks of a stored row that the application still owns.
#[derive(Clone, Copy)]
pub struct RowChecks {
    /// The key of a debt that was added to a retirement later. Other rows have none.
    pub supplemental_key: fn(&Document) -> Result<Option<String>, WriterError>,
    /// Whether a text has the form of a mint's name.
    pub mint_name: fn(&str) -> bool,
}

/// Verify the key, the shard and the counters of a stored row before its content is used.
// formal: blocked — Read the fields in their original order for outbox_stored_identity. | BSON boundary | The stored document is outside the proof. | outbox_debt_row::a_stored_row_keeps_its_own_key
pub fn verify_stored_identity(row: &Document, checks: RowChecks) -> Result<(), WriterError> {
    outbox_stored_identity::verify_stored_identity(&StoredDebtIdentity { row, checks })
}

struct StoredDebtIdentity<'a> {
    row: &'a Document,
    checks: RowChecks,
}

impl StoredDebtIdentityPort for StoredDebtIdentity<'_> {
    type Error = WriterError;

    // formal: no decision — Read the requested field with the original BSON text decoder.
    fn text(&self, field: &'static str) -> Result<&str, WriterError> {
        string(self.row, field)
    }

    // formal: no decision — Read the requested field with the original BSON integer decoder.
    fn integer(&self, field: &'static str) -> Result<i64, WriterError> {
        integer(self.row, field)
    }

    // formal: no decision — Read the requested field with the original optional integer decoder.
    fn optional_integer(&self, field: &'static str) -> Result<Option<i64>, WriterError> {
        optional_integer(self.row, field)
    }

    // formal: no decision — Read the kind using the existing stored kind decoder.
    fn kind(&self) -> Result<CompensationDebtKind, WriterError> {
        kind(self.row)
    }

    // formal: no decision — Read the original stored fence.
    fn fence(&self) -> Result<u64, WriterError> {
        fence(self.row)
    }

    // formal: no decision — Ask the application for the key of a later retirement debt.
    fn supplemental_key(&self) -> Result<Option<String>, WriterError> {
        (self.checks.supplemental_key)(self.row)
    }

    // formal: no decision — Forward the observed origin's existing debt key for the same kind.
    fn native_key(&self, kind: CompensationDebtKind) -> Result<Option<String>, WriterError> {
        Ok(native_origin(self.row)?.map(|origin| origin.debt_key(kind)))
    }

    // formal: no decision — Derive the historical key with the original migration function.
    fn historical_key(&self, sandbox: &str, kind: CompensationDebtKind, fence: u64) -> String {
        cma_service_migrations::atomic_lifecycle::debt_key(sandbox, kind.as_str(), fence)
    }

    // formal: no decision — Keep the original status decoder's refusal.
    fn status(&self) -> Result<(), WriterError> {
        status(self.row).map(|_| ())
    }

    // formal: no decision — Return the original fixed envelope refusal.
    fn invalid_envelope(&self) -> WriterError {
        WriterError::Invalid("stored debt envelope")
    }
}
