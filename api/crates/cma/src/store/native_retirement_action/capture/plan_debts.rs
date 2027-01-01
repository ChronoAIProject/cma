//! In-memory outbox debt write planning for unified retirement `bulk_write`.

use crate::store::outbox_debts::DebtOriginExt as _;
use std::collections::BTreeSet;

use layer2_core::CompensationDebtKind;
use mongodb::bson::Document;
use mongodb::Namespace;

use super::{debt_writer_error, DebtPlan, MongoSandboxStore, RetirementInventory};
use crate::store::native_retirement_action::bulk_batch::{
    RetirementWriteBatch, WriteCheck, WriteErrorClass,
};
use crate::store::outbox_debts::{
    CredentialTarget, DebtWriteOp, ExpectedDebtGroup, ExpectedDebtGroups, Origin, PendingIntent,
    RetireDebtContext, RetirementNoEffectProof,
};
use crate::store::sandbox_transactions::ApplyError as RetirementApplyError;

impl RetirementInventory {
    /// Plan retirement debt writes onto `batch` with zero DB round-trips when
    /// all inputs are fresh and prefetched; otherwise fall back to `write_debts`.
    pub(in crate::store) async fn plan_or_write_debts(
        self,
        store: &MongoSandboxStore,
        tx: &mut mongodb::ClientSession,
        origin: &Origin,
        now_ms: i64,
        retiring_parent: Option<&Document>,
        batch: &mut RetirementWriteBatch,
    ) -> Result<(ExpectedDebtGroups, Vec<RetirementNoEffectProof>), RetirementApplyError> {
        if let Some((expected, no_effect, ops)) =
            self.try_plan_debts(store, origin, now_ms, retiring_parent)?
        {
            let ns = Namespace::new(&store.sandboxes.namespace().db, "outbox_debts");
            for op in ops {
                match op {
                    DebtWriteOp::Insert(doc) => {
                        batch.push_insert(ns.clone(), doc, WriteErrorClass::OutboxDebt);
                    }
                    DebtWriteOp::UpdateMatchedOne { filter, update } => {
                        batch.push_update_one(
                            ns.clone(),
                            filter,
                            update,
                            false,
                            WriteCheck::MatchedOne,
                            WriteErrorClass::OutboxDebt,
                        );
                    }
                }
            }
            return Ok((expected, no_effect));
        }
        self.write_debts(store, tx, origin, now_ms, retiring_parent)
            .await
    }

    fn try_plan_debts(
        &self,
        store: &MongoSandboxStore,
        origin: &Origin,
        now_ms: i64,
        retiring_parent: Option<&Document>,
    ) -> Result<
        Option<(
            ExpectedDebtGroups,
            Vec<RetirementNoEffectProof>,
            Vec<DebtWriteOp>,
        )>,
        RetirementApplyError,
    > {
        use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
        let (Some(_), Some(_)) = (retiring_parent, self.known_debt_ids.as_ref()) else {
            return Ok(None);
        };
        let writer = store.outbox_debts();
        let authority = &self.credential_authority;
        let known_debt_ids = self.known_debt_ids.as_ref();
        let new_key = origin.debt_key(CredentialRevoke);
        let mut plan = DebtPlan {
            origin,
            intents: Vec::with_capacity(3),
            no_effect: Vec::new(),
        };
        let mut ops = Vec::with_capacity(4);
        let mut already_planned = BTreeSet::new();
        let mut credential_refs = self.prior_credential.clone();
        let mut sealed_in_transfer = false;
        let credential_intent = if let Some(guard) = &self.mint_guard {
            let Some(planned_guard) = writer
                .plan_mint_guard_transfer_for_retirement(
                    guard,
                    origin,
                    &self.credential,
                    now_ms,
                    RetireDebtContext {
                        parent: retiring_parent,
                        guard_row: self.mint_guard_row.as_ref(),
                        known_debt_ids,
                    },
                    Some(|targets: Vec<CredentialTarget>| authority.bind(origin, targets)),
                )
                .map_err(debt_writer_error)?
            else {
                return Ok(None);
            };
            sealed_in_transfer = planned_guard
                .group
                .debts
                .iter()
                .any(|debt| debt.key == new_key);
            credential_refs.extend(planned_guard.group.debts);
            ops.extend(planned_guard.ops);
            already_planned.extend(planned_guard.inserted_keys);
            None
        } else {
            (!self.credential.is_empty())
                .then(|| PendingIntent::CredentialRevoke(self.credential.clone()))
        };
        let expected = ExpectedDebtGroups {
            credential: plan.group(CredentialRevoke, credential_intent, credential_refs),
            channel: plan.group(
                ChannelUnbind,
                (!self.channels.is_empty())
                    .then(|| PendingIntent::ChannelUnbind(self.channels.clone())),
                self.prior_channel.clone(),
            ),
            home: plan.group(
                HomeStorageRelease,
                crate::sandbox::native_retire::retirement_home_intent(self.home.clone()),
                self.prior_home.clone(),
            ),
        };
        let seal_credential = (!sealed_in_transfer
            && matches!(
                &expected.credential,
                ExpectedDebtGroup::Debts { debts } if debts.iter().any(|debt| debt.key == new_key)
            ))
        .then_some(|targets: Vec<CredentialTarget>| authority.bind(origin, targets));
        let Some(pending_ops) = writer
            .plan_pending_debts_for_retirement(
                origin,
                &plan.intents,
                now_ms,
                RetireDebtContext {
                    parent: retiring_parent,
                    guard_row: None,
                    known_debt_ids,
                },
                &already_planned,
                seal_credential,
            )
            .map_err(debt_writer_error)?
        else {
            return Ok(None);
        };
        ops.extend(pending_ops);
        Ok(Some((expected, plan.no_effect, ops)))
    }
}
