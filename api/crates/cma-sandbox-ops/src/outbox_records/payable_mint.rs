//! Read in the caller's transaction whether one referenced debt pays a retirement's exact mint.

use bson::Document;
use cma_core_store::outbox_debt_storage::WriterError;
use cma_core_store::outbox_debt_transaction::DebtSession;
use cma_types::{CompensationDebtKind, OutboxStatus};

use super::fields::{status, string};
use super::row_state::{decode_payload, linked_guard_matches, source_guard, validate_state};
use super::settlement::{reference_matches_retirement, reference_settled};
use super::stored_identity::{verify_stored_identity, RowChecks};
use super::{kind, native_origin, DebtPayload};
use crate::outbox_payable_mint::{self, PayableMintPort};
use crate::outbox_payable_mint_rules::{MintCoordinates, PayablePayload, PayableRequest};
use crate::outbox_shared_values::{CredentialTarget, Origin};

const CREDENTIAL: CompensationDebtKind = CompensationDebtKind::CredentialRevoke;

/// Whether the referenced row pays exactly this mint for the asking retirement.
// formal: blocked — Lend the row and the same session to outbox_payable_mint::reference_payable_mint. | MongoDB driver | The driver call and its session are outside the proof. | outbox_settlement_proof::a_mint_is_payable_only_in_its_own_debt
pub async fn reference_payable_mint<'a>(
    debts: &mut DebtSession<'a>,
    row: &'a Document,
    retirement: &'a Origin,
    mint: &CredentialTarget,
    checks: RowChecks,
) -> Result<bool, WriterError> {
    outbox_payable_mint::reference_payable_mint(
        &PayableMintRow {
            row,
            retirement,
            checks,
        },
        debts,
        retirement.owner_id.as_str(),
        retirement.sandbox_id.as_str(),
        mint_request(mint),
    )
    .await
}

struct PayableMintRow<'a> {
    row: &'a Document,
    retirement: &'a Origin,
    checks: RowChecks,
}

#[async_trait::async_trait]
impl<'a> PayableMintPort for PayableMintRow<'a> {
    type Error = WriterError;
    type Row = Document;
    type Transaction = DebtSession<'a>;

    // formal: no decision — Invoke the original stored envelope verifier.
    fn verify_identity(&self) -> Result<(), WriterError> {
        verify_stored_identity(self.row, self.checks)
    }

    // formal: no decision — Render the existing target error.
    fn invalid_mint(&self) -> WriterError {
        WriterError::Invalid("payable mint target")
    }

    // formal: no decision — Read the original durable debt kind.
    fn kind(&self) -> Result<CompensationDebtKind, WriterError> {
        kind(self.row)
    }

    // formal: no decision — Read the stored owner field.
    fn owner(&self) -> Result<&str, WriterError> {
        string(self.row, "owner_id")
    }

    // formal: no decision — Read the stored Sandbox field.
    fn sandbox(&self) -> Result<&str, WriterError> {
        string(self.row, "sandbox_id")
    }

    // formal: no decision — Invoke the shared retirement-reference validator.
    fn matches_retirement(&self) -> Result<bool, WriterError> {
        reference_matches_retirement(self.row, self.retirement)
    }

    // formal: no decision — Decode the original status field.
    fn status(&self) -> Result<OutboxStatus, WriterError> {
        status(self.row)
    }

    // formal: no decision — Read the canonical settlement with the same transaction and retirement.
    async fn settled(&self, debts: &mut DebtSession<'a>) -> Result<bool, WriterError> {
        reference_settled(debts, self.row, Some(self.retirement), self.checks).await
    }

    // formal: no decision — Preserve the original native-origin error and phase-validator outcome.
    fn pending_state(&self) -> Result<bool, WriterError> {
        Ok(validate_state(self.row, CREDENTIAL, native_origin(self.row)?.as_ref()).is_ok())
    }

    // formal: no decision — Read the original optional source guard.
    fn source_guard(&self) -> Result<Option<&str>, WriterError> {
        source_guard(self.row)
    }

    // formal: no decision — Read the same guard with the same transaction.
    async fn read_guard(
        &self,
        debts: &mut DebtSession<'a>,
        key: &str,
    ) -> Result<Option<Document>, WriterError> {
        debts.read(key).await
    }

    // formal: no decision — Preserve the original guard-link validator and its refusal on malformed linkage.
    fn linked_guard(&self, guard: &Document) -> bool {
        let verify = |row: &Document| verify_stored_identity(row, self.checks);
        linked_guard_matches(guard, self.row, verify).unwrap_or(false)
    }

    // formal: no decision — Read the original target evidence through the BSON decoder.
    fn payload(&self) -> Result<PayablePayload, WriterError> {
        decode_payable_payload(self.row)
    }
}

// formal: no decision — Project the exact fields of the original requested Mint variant.
pub fn mint_request(target: &CredentialTarget) -> PayableRequest<'_> {
    match target {
        CredentialTarget::Mint {
            mint_op_id,
            provider_identity,
            request_digest,
        } => PayableRequest::Mint(MintCoordinates {
            operation: mint_op_id,
            provider: provider_identity,
            digest: request_digest,
        }),
        CredentialTarget::Key { .. } => PayableRequest::Key,
    }
}

// formal: no decision — Project the exact fields of the original decoded Mint variant.
fn owned_mint_coordinates(target: CredentialTarget) -> Option<MintCoordinates<String>> {
    match target {
        CredentialTarget::Mint {
            mint_op_id,
            provider_identity,
            request_digest,
        } => Some(MintCoordinates {
            operation: mint_op_id,
            provider: provider_identity,
            digest: request_digest,
        }),
        CredentialTarget::Key { .. } => None,
    }
}

// formal: no decision — Preserve native-origin errors and project the original decoded target shape.
pub fn decode_payable_payload(row: &Document) -> Result<PayablePayload, WriterError> {
    let origin = native_origin(row)?;
    Ok(match decode_payload(row, CREDENTIAL, origin.as_ref()) {
        Ok(DebtPayload::Credentials(targets)) => {
            PayablePayload::Targets(targets.into_iter().map(owned_mint_coordinates).collect())
        }
        Ok(DebtPayload::MigratedCredential {
            mint,
            key_ids,
            unobserved,
        }) => PayablePayload::Historical {
            mint: mint.and_then(owned_mint_coordinates),
            keys: key_ids.len(),
            unobserved,
        },
        _ => PayablePayload::Other,
    })
}
