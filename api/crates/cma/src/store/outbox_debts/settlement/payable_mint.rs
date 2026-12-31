//! Whether one referenced credential debt pays a retirement's exact Mint.

use super::*;
use cma_sandbox_ops::outbox_settlement_rules::migrated_mint_payable;

impl OutboxDebtStore {
    /// Whether this referenced credential debt pays the retirement's exact
    /// Mint: canonically settled under that retirement, or still pending in a
    /// valid phase, held or claimed included. A dead letter, another status,
    /// another retirement or another target never pays it.
    pub(in crate::store) async fn reference_payable_mint(
        &self,
        tx: &mut ClientSession,
        row: &Document,
        retirement: &Origin,
        mint: &CredentialTarget,
    ) -> Result<bool, WriterError> {
        verify_stored_identity(row)?;
        if !matches!(mint, CredentialTarget::Mint { .. }) {
            return Err(WriterError::Invalid("payable mint target"));
        }
        if kind(row)? != CREDENTIAL
            || string(row, "owner_id")? != retirement.owner_id.as_str()
            || string(row, "sandbox_id")? != retirement.sandbox_id.as_str()
            || !reference_matches_retirement(row, retirement)?
        {
            return Ok(false);
        }
        let state = status(row)?;
        let phase_valid = if state == SETTLED {
            self.reference_settled(tx, row, Some(retirement)).await?
        } else if state == PENDING {
            self.pending_phase_valid(tx, row).await?
        } else {
            false
        };
        Ok(phase_valid && names_mint(row, mint)?)
    }

    /// A pending row's phase and, when it continues a guard, its exact link.
    async fn pending_phase_valid(
        &self,
        tx: &mut ClientSession,
        row: &Document,
    ) -> Result<bool, WriterError> {
        if validate_state(row, CREDENTIAL, native_origin(row)?.as_ref()).is_err() {
            return Ok(false);
        }
        let Some(source_key) = source_guard(row)? else {
            return Ok(true);
        };
        let Some(source) = self.read(tx, source_key).await? else {
            return Ok(false);
        };
        Ok(linked_guard_matches(&source, row).unwrap_or(false))
    }
}

/// Whether the canonical decoder names exactly this Mint as a payable target,
/// from a targets array or a historical Mint the worker can dispatch.
fn names_mint(row: &Document, mint: &CredentialTarget) -> Result<bool, WriterError> {
    let origin = native_origin(row)?;
    Ok(
        match super::super::row_state::decode_payload(row, CREDENTIAL, origin.as_ref()) {
            Ok(DebtPayload::Credentials(targets)) => targets.contains(mint),
            Ok(DebtPayload::MigratedCredential {
                mint: Some(stored),
                key_ids,
                unobserved,
            }) => migrated_mint_payable(&stored == mint, key_ids.len(), unobserved),
            _ => false,
        },
    )
}

#[cfg(test)]
#[path = "payable_mint_tests.rs"]
mod tests;
