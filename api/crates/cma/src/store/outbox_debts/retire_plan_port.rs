//! Bind bulk retirement planning to the existing custody and BSON codecs.

use std::collections::BTreeSet;

use super::*;
use cma_sandbox_ops::outbox_records::retire_plan::RetirementCodec;
use cma_sandbox_ops::outbox_retire_plan;

pub(in crate::store) use cma_core_store::outbox_debt_storage::DebtWriteOp;

pub(in crate::store) struct PlannedGuardTransfer {
    pub group: RetireCredentialGroup,
    pub ops: Vec<DebtWriteOp>,
    pub inserted_keys: BTreeSet<String>,
}

impl OutboxDebtStore {
    // formal: no decision — Forward the prefetched custody to the retirement plan.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::store) fn plan_mint_guard_transfer_for_retirement(
        &self,
        guard: &GuardRef,
        retire: &Origin,
        targets: &[CredentialTarget],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        seal: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<Option<PlannedGuardTransfer>, WriterError> {
        Ok(outbox_retire_plan::plan_mint_guard_transfer(
            &RetirementCodec {
                checks: super::writer::CHECKS,
            },
            guard,
            retire,
            targets,
            now_ms,
            context,
            seal,
        )?
        .map(|plan| PlannedGuardTransfer {
            group: RetireCredentialGroup { debts: plan.debts },
            ops: plan.ops,
            inserted_keys: plan.inserted_keys,
        }))
    }

    // formal: no decision — Forward the exact already-planned set and optional credential seal.
    pub(in crate::store) fn plan_pending_debts_for_retirement(
        &self,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
        context: RetireDebtContext<'_>,
        already_planned: &BTreeSet<String>,
        seal: Option<impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
    ) -> Result<Option<Vec<DebtWriteOp>>, WriterError> {
        outbox_retire_plan::plan_pending_retirement(
            &RetirementCodec {
                checks: super::writer::CHECKS,
            },
            origin,
            intents,
            now_ms,
            context,
            already_planned,
            seal,
        )
    }
}
