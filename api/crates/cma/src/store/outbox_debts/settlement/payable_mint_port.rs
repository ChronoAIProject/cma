//! Bind payable Mint qualification to the existing MongoDB transaction.

use super::*;
use cma_sandbox_ops::{
    outbox_payable_mint::{reference_payable_mint, PayableMintPort},
    outbox_payable_mint_rules::{MintCoordinates, PayablePayload, PayableRequest},
};

impl OutboxDebtStore {
    // formal: no decision — Forward the same transaction, stored row and retirement to Sandbox Ops.
    pub(in crate::store) async fn reference_payable_mint(
        &self,
        tx: &mut ClientSession,
        row: &Document,
        retirement: &Origin,
        mint: &CredentialTarget,
    ) -> Result<bool, WriterError> {
        reference_payable_mint(
            &PayableMintStore {
                store: self,
                row,
                retirement,
            },
            tx,
            retirement.owner_id.as_str(),
            retirement.sandbox_id.as_str(),
            mint_request(mint),
        )
        .await
    }
}

struct PayableMintStore<'a> {
    store: &'a OutboxDebtStore,
    row: &'a Document,
    retirement: &'a Origin,
}

#[async_trait::async_trait]
impl PayableMintPort for PayableMintStore<'_> {
    type Error = WriterError;
    type Row = Document;
    type Transaction = ClientSession;

    // formal: no decision — Invoke the original stored envelope verifier.
    fn verify_identity(&self) -> Result<(), WriterError> {
        verify_stored_identity(self.row)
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
    async fn settled(&self, tx: &mut ClientSession) -> Result<bool, WriterError> {
        self.store
            .reference_settled(tx, self.row, Some(self.retirement))
            .await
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
        tx: &mut ClientSession,
        key: &str,
    ) -> Result<Option<Document>, WriterError> {
        self.store.read(tx, key).await
    }

    // formal: no decision — Preserve the original guard-link validator and its refusal on malformed linkage.
    fn linked_guard(&self, guard: &Document) -> bool {
        linked_guard_matches(guard, self.row, verify_stored_identity).unwrap_or(false)
    }

    // formal: no decision — Read the original target evidence through the BSON decoder.
    fn payload(&self) -> Result<PayablePayload, WriterError> {
        decode_payable_payload(self.row)
    }
}

// formal: no decision — Project the exact fields of the original requested Mint variant.
fn mint_request(target: &CredentialTarget) -> PayableRequest<'_> {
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
fn decode_payable_payload(row: &Document) -> Result<PayablePayload, WriterError> {
    let origin = native_origin(row)?;
    Ok(
        match super::super::row_state::decode_payload(row, CREDENTIAL, origin.as_ref()) {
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
        },
    )
}

#[cfg(test)]
fn names_mint(row: &Document, mint: &CredentialTarget) -> Result<bool, WriterError> {
    let payload = decode_payable_payload(row)?;
    use cma_sandbox_ops::outbox_payable_mint_rules::{payable_payload, payable_request};
    Ok(payable_request(mint_request(mint)).is_some_and(|mint| payable_payload(payload, &mint)))
}

#[cfg(test)]
#[path = "payable_mint_tests.rs"]
mod tests;
