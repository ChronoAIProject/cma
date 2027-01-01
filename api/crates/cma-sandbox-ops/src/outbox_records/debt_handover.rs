//! Hand the guard of a mint over to the retirement that won, in the caller's transaction.

use std::borrow::Cow;
use std::collections::BTreeSet;

use bson::{doc, Document};
use cma_core_store::outbox_debt_state::{GuardResolution, RetireLink};
use cma_core_store::outbox_debt_storage::{RetireDebtPlanContext, WriterError};
use serde::Deserialize;

use super::debt_transaction::{validate_guard_row, DebtTransaction};
use super::fields::{decode, encode, optional_document, status, string};
use super::identity::{
    DebtOriginStorageExt as _, GuardStorageExt as _, MintIdentityStorageExt as _,
};
use super::row_state::{guard_resolution, retirement_link_from_origin};
use super::settlement::{observed_guard, plan_link, recorded_link};
use super::stored_identity::verify_stored_identity;
use super::{fence, kind, mint_projection, native_origin, prepared, CREDENTIAL};
use crate::outbox_custody_rules::custody_write_matched;
use crate::outbox_debt_claim::SealedCredentialAuthority;
use crate::outbox_debt_settlement_rules::{
    preemption_names, reservations_complete, reserved_debt, ReservedDebt,
};
use crate::outbox_debt_write_rules::{
    guard_handover, preemption_proof, GuardHandover, PreemptionProof,
};
use crate::outbox_retire_plan_rules::{
    mint_guard_transfer_route, retirement_successor_write, retirement_target_route,
    MintGuardTransferRoute, RetirementPlanLink, RetirementSuccessorWrite, RetirementTargetRoute,
};
use crate::outbox_row_state_rules::{debt_has_payable_targets, row_link_identity};
use crate::outbox_settlement_rules::retirement_reservation_fence;
use crate::outbox_shared_values::{
    CredentialTarget, DebtRef, GuardRef, Origin, RetireCredentialGroup,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetirementPreemption {
    predecessor_op_id: String,
    predecessor_write_fence: u64,
    retire_op_id: String,
    retire_fence: u64,
    reserved_debts: Vec<DebtRef>,
}

impl DebtTransaction<'_> {
    // formal: blocked — Read every reserved debt on the same session through preemption_proof, preemption_names, retirement_reservation_fence, reserved_debt and reservations_complete. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_handover::a_handover_proves_every_skipped_fence
    async fn verify_guard_preemption(
        &mut self,
        guard: &GuardRef,
        retire: &Origin,
        parent: &Document,
    ) -> Result<(), WriterError> {
        let evidence = optional_document(parent, "retirement_preemption")?;
        let predecessor = plan_link(&guard.origin.op_id, guard.origin.write_fence);
        let winner = plan_link(&retire.op_id, retire.op_fence);
        match preemption_proof(evidence.is_some(), predecessor.fence, winner.fence) {
            PreemptionProof::Direct => return Ok(()),
            PreemptionProof::Superseded => return Err(WriterError::Superseded),
            PreemptionProof::Stored => {}
        }
        let proof: RetirementPreemption = decode(evidence.ok_or(WriterError::Superseded)?)?;
        if !preemption_names(
            plan_link(&proof.predecessor_op_id, proof.predecessor_write_fence),
            predecessor,
            plan_link(&proof.retire_op_id, proof.retire_fence),
            winner,
        ) {
            return Err(WriterError::Superseded);
        }
        let first = guard.origin.write_fence + 1;
        let mut reserved = BTreeSet::new();
        for reference in proof.reserved_debts {
            if !retirement_reservation_fence(first, retire.op_fence, reference.origin_fence) {
                return Err(WriterError::Invalid("retirement reservation fence"));
            }
            let row = self.debts.read(&reference.key).await?;
            let row = row.ok_or(WriterError::Missing)?;
            verify_stored_identity(&row, self.checks.rows)?;
            let stored = ReservedDebt {
                kind: kind(&row)?,
                fence: fence(&row)?,
                sandbox: string(&row, "sandbox_id")?,
                owner: string(&row, "owner_id")?,
            };
            let expected = ReservedDebt {
                kind: reference.kind,
                fence: reference.origin_fence,
                sandbox: retire.sandbox_id.as_str(),
                owner: retire.owner_id.as_str(),
            };
            if !reserved_debt(native_origin(&row)?.is_some(), stored, expected) {
                return Err(WriterError::Invalid("retirement reservation identity"));
            }
            reserved.insert(reference.origin_fence);
        }
        if !reservations_complete(reserved.len(), first, retire.op_fence) {
            return Err(WriterError::Invalid(
                "incomplete retirement reservation proof",
            ));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    // formal: blocked — Follow the route that outbox_retire_plan_rules::mint_guard_transfer_route names. The successor debt is stored before the guard resolves. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_handover::a_dispatched_mint_moves_to_the_retirement
    pub(super) async fn transfer(
        &mut self,
        guard: &GuardRef,
        retire: &Origin,
        parent: &Document,
        targets: &[CredentialTarget],
        now_ms: i64,
        context: RetireDebtPlanContext<'_>,
        seal: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<RetireCredentialGroup, WriterError> {
        let row = match context.guard_row {
            Some(row) => {
                validate_guard_row(guard, row)?;
                Cow::Borrowed(row)
            }
            None => Cow::Owned(self.read_guard(guard).await?),
        };
        let original = guard.origin.reference(CREDENTIAL);
        let successor = retire.reference(CREDENTIAL);
        let link = retirement_link_from_origin(retire);
        let mint = prepared(&row)?.map(|identity| identity.target(guard.mint_key.as_str()));
        let stat = status(&row)?;
        let resolution = guard_resolution(&row)?;
        let mut extra = Vec::new();
        for target in targets {
            let guarded = mint.as_ref().and_then(mint_projection);
            match retirement_target_route(guard.mint_key.as_str(), guarded, mint_projection(target))
            {
                RetirementTargetRoute::Preserve => extra.push(target.clone()),
                RetirementTargetRoute::AlreadyGuarded => {}
                RetirementTargetRoute::Conflict => return Err(WriterError::DuplicateConflict),
            }
        }
        let mut debts = vec![original];
        let mut source_guard = None;
        let mut resolve = None;
        let winner = plan_link(&link.op_id, link.fence);
        let observed = observed_guard(resolution.as_ref());
        match mint_guard_transfer_route(stat, observed, mint.is_some(), winner) {
            MintGuardTransferRoute::Fresh => {
                self.verify_guard_preemption(guard, retire, parent).await?;
                resolve = Some(match guard_handover(mint) {
                    GuardHandover::Transfer(mint) => {
                        extra.push(mint);
                        source_guard = Some(guard.debt_key.as_str());
                        GuardResolution::TransferredTo {
                            retirement: link,
                            successor_key: successor.key.clone(),
                        }
                    }
                    GuardHandover::NeverDispatched => GuardResolution::DispatchNeverReserved {
                        retirement: Some(link),
                    },
                });
            }
            MintGuardTransferRoute::Preserve => {}
            MintGuardTransferRoute::WriteSuccessor => {
                extra.push(mint.ok_or(WriterError::Invalid("successful mint identity"))?);
                source_guard = Some(guard.debt_key.as_str());
                self.link_successful_guard(guard, &row, &link, &successor.key)
                    .await?;
            }
            MintGuardTransferRoute::MissingSuccessfulMint => {
                return Err(WriterError::Invalid("successful mint identity"));
            }
            // The bulk plan leaves a guard that was already handed over to this path.
            MintGuardTransferRoute::FallBack => {
                let (key, recorded) = recorded_transfer(resolution.as_ref());
                if !row_link_identity(key, recorded, &successor.key, winner) {
                    return Err(WriterError::Superseded);
                }
                extra.push(mint.ok_or(WriterError::Invalid("transferred mint identity"))?);
                source_guard = Some(guard.debt_key.as_str());
            }
            MintGuardTransferRoute::Superseded => return Err(WriterError::Superseded),
        }
        if debt_has_payable_targets(extra.len()) {
            let known = context.known_debt_ids;
            self.put_credential(retire, extra, source_guard, now_ms, known, seal)
                .await?;
            debts.push(successor);
        }
        if let Some(resolution) = resolve {
            self.resolve_guard(guard, &row, resolution, None).await?;
        }
        Ok(RetireCredentialGroup { debts })
    }

    // formal: blocked — Record the successor once through outbox_retire_plan_rules::retirement_successor_write. Another recorded successor refuses. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_handover::a_cleared_guard_names_one_successor
    async fn link_successful_guard(
        &mut self,
        guard: &GuardRef,
        row: &Document,
        retirement: &RetireLink,
        key: &str,
    ) -> Result<(), WriterError> {
        let successor = doc! {"retirement": encode(retirement)?, "key": key};
        let recorded = optional_document(row, "retirement_successor")?;
        match retirement_successor_write(recorded.map(|stored| *stored == successor)) {
            RetirementSuccessorWrite::Keep => return Ok(()),
            RetirementSuccessorWrite::Conflict => return Err(WriterError::DuplicateConflict),
            RetirementSuccessorWrite::Write => {}
        }
        let cleared = encode(&GuardResolution::GuardClearedOnSuccess)?;
        let envelope = guard.envelope()?;
        let matched = self
            .debts
            .link_successor(envelope, cleared, successor)
            .await?;
        if !custody_write_matched(matched) {
            return Err(WriterError::Superseded);
        }
        Ok(())
    }
}

// formal: no decision — Borrow the successor key and the retirement that a handed-over guard recorded.
fn recorded_transfer(
    resolution: Option<&GuardResolution>,
) -> (Option<&str>, Option<RetirementPlanLink<'_>>) {
    match resolution {
        Some(GuardResolution::TransferredTo {
            retirement,
            successor_key,
        }) => (Some(successor_key), Some(recorded_link(retirement))),
        _ => (None, None),
    }
}
