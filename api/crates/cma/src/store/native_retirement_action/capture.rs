//! Inventory captured in the same session as the retirement seal.
use super::transaction::{child_error as invalid, prior_pool_claim, PriorPoolClaim};
use super::{debt_writer_error, MongoSandboxStore};
use crate::sandbox::{CredentialIssuance, IssuanceIdentity};
use crate::store::sandbox_transactions::{
    atomic_retire::RetirePrefetch, ApplyError as RetirementApplyError,
};
use cma_core_store::sandbox_storage::retirement_parent_custody::rules::{
    retirement_debt_expectation_valid, retirement_debt_groups_valid, RetirementDebtExpectation,
    RetirementDebtReference,
};
use cma_core_store::stored_value::{boolean, readable, text, StoredNull};
#[cfg(test)]
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::{CompensationDebtKind, WorkspaceId};
use mongodb::{
    bson::{self, doc, Bson, Document},
    ClientSession,
};
use std::collections::{BTreeMap, BTreeSet};

mod close_agents;
mod credential_authority;
mod detached_home;
mod mint;
mod plan_debts;

pub(super) use close_agents::{close_agents, ClosedAgents};

use crate::store::outbox_debts::{
    CredentialTarget, DebtRef, ExpectedDebtGroup, ExpectedDebtGroups, GuardRef, HomeReleaseTarget,
    Origin, PendingIntent, RetireDebtContext, RetirementNoEffectProof, UnbindTarget,
};

/// Inventory is read after fencing the parent, in the session that disables
/// the corresponding local authorities. Earlier obligations keep their keys.
#[derive(Default)]
pub(in crate::store) struct RetirementInventory {
    pub credential: Vec<CredentialTarget>,
    pub mint_guard: Option<GuardRef>,
    mint_guard_row: Option<Document>,
    known_debt_ids: Option<BTreeSet<String>>,
    credential_authority: credential_authority::OriginalIssuance,
    pub channels: Vec<UnbindTarget>,
    pub home: Vec<HomeReleaseTarget>,
    pub prior_credential: Vec<DebtRef>,
    pub prior_channel: Vec<DebtRef>,
    pub prior_home: Vec<DebtRef>,
    pool_claim_guards_to_activate: Vec<String>,
    pub removed_workspace_ids: Vec<WorkspaceId>,
    pub(in crate::store) pre_closed_agent_ids: Vec<layer2_core::AgentId>,
    pub(in crate::store) deferred_agents: Option<super::batch_close::DeferredAgentsBatch>,
    pub(in crate::store) workspace_writes: super::bulk_batch::RetirementWriteBatch,
}

struct DebtPlan<'a> {
    origin: &'a Origin,
    intents: Vec<PendingIntent>,
    no_effect: Vec<RetirementNoEffectProof>,
}

// Exercised by store::native_retirement_action::capture::tests::retirement_expected_debts_check_every_home_reference
// and store::native_retirement_action::capture::tests::retirement_expected_debts_refuse_foreign_evidence_and_debts.
// formal: no decision — Supply the original groups and return their exact validation outcome from cma_core_store::sandbox_storage::retirement_parent_custody::rules::retirement_debt_groups_valid and cma_core_store::sandbox_storage::retirement_parent_custody::rules::retirement_debt_expectation_valid.
pub(in crate::store) fn validate_expected_debts(
    origin: &Origin,
    expected: &ExpectedDebtGroups,
) -> Result<(), RetirementApplyError> {
    let validate = |group: &ExpectedDebtGroup, kind| {
        let admitted_key = origin.debt_key(kind);
        match group {
            ExpectedDebtGroup::NoEffect { evidence_id } => {
                retirement_debt_expectation_valid(RetirementDebtExpectation::NoEffect {
                    observed: evidence_id,
                    expected: &no_effect_id(origin, kind),
                })
            }
            ExpectedDebtGroup::Debts { debts } => {
                let references: Vec<_> = debts
                    .iter()
                    .map(|debt| RetirementDebtReference {
                        key: &debt.key,
                        kind: debt.kind,
                        origin_fence: debt.origin_fence,
                    })
                    .collect();
                retirement_debt_expectation_valid(RetirementDebtExpectation::Debts {
                    references: &references,
                    kind,
                    admitted_key: &admitted_key,
                    admitted_fence: origin.op_fence,
                })
            }
        }
    };
    if !retirement_debt_groups_valid(
        &expected.credential,
        &expected.channel,
        &expected.home,
        validate,
    ) {
        return Err(invalid(
            "retirement expected debts disagree with the admitted operation",
        ));
    }
    Ok(())
}

fn no_effect_id(origin: &Origin, kind: CompensationDebtKind) -> String {
    origin
        .key_tree()
        .compensation_effect_key(kind, "no_effect", origin.owner_id.as_str())
        .as_str()
        .to_owned()
}

impl DebtPlan<'_> {
    fn group(
        &mut self,
        kind: CompensationDebtKind,
        pending: Option<PendingIntent>,
        mut earlier: Vec<DebtRef>,
    ) -> ExpectedDebtGroup {
        let key = self.origin.debt_key(kind);
        if let Some(intent) = pending {
            self.intents.push(intent);
            earlier.push(DebtRef {
                key,
                kind,
                origin_fence: self.origin.op_fence,
            });
        } else if earlier.is_empty() {
            let evidence_id = no_effect_id(self.origin, kind);
            self.no_effect.push(RetirementNoEffectProof {
                evidence_id: evidence_id.clone(),
                kind,
                owner_id: self.origin.owner_id.clone(),
                sandbox_id: self.origin.sandbox_id.clone(),
                op_id: self.origin.op_id.clone(),
                origin_fence: self.origin.op_fence,
            });
            return ExpectedDebtGroup::NoEffect { evidence_id };
        }
        earlier.sort_unstable_by(|left, right| left.key.cmp(&right.key));
        earlier.dedup();
        ExpectedDebtGroup::Debts { debts: earlier }
    }
}

impl RetirementInventory {
    pub(in crate::store) async fn write_debts(
        self,
        store: &MongoSandboxStore,
        tx: &mut ClientSession,
        origin: &Origin,
        now_ms: i64,
        retiring_parent: Option<&Document>,
    ) -> Result<(ExpectedDebtGroups, Vec<RetirementNoEffectProof>), RetirementApplyError> {
        use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
        let writer = store.outbox_debts();
        let authority = self.credential_authority;
        let known_debt_ids = self.known_debt_ids.as_ref();
        let new_key = origin.debt_key(CredentialRevoke);
        let mut plan = DebtPlan {
            origin,
            intents: Vec::with_capacity(3),
            no_effect: Vec::new(),
        };
        let mut credential_refs = self.prior_credential;
        let mut sealed_in_transfer = false;
        let credential_intent = if let Some(guard) = self.mint_guard {
            let group = writer
                .transfer_mint_guard_for_retirement(
                    tx,
                    &guard,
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
                .await
                .map_err(debt_writer_error)?;
            sealed_in_transfer = group.debts.iter().any(|debt| debt.key == new_key);
            credential_refs.extend(group.debts);
            None
        } else {
            (!self.credential.is_empty())
                .then_some(PendingIntent::CredentialRevoke(self.credential))
        };
        let expected = ExpectedDebtGroups {
            credential: plan.group(CredentialRevoke, credential_intent, credential_refs),
            channel: plan.group(
                ChannelUnbind,
                (!self.channels.is_empty()).then_some(PendingIntent::ChannelUnbind(self.channels)),
                self.prior_channel,
            ),
            home: plan.group(
                HomeStorageRelease,
                crate::sandbox::native_retire::retirement_home_intent(self.home),
                self.prior_home,
            ),
        };
        let seal_credential = (!sealed_in_transfer
            && matches!(
                &expected.credential,
                ExpectedDebtGroup::Debts { debts } if debts.iter().any(|debt| debt.key == new_key)
            ))
        .then_some(|targets: Vec<CredentialTarget>| authority.bind(origin, targets));
        writer
            .upsert_pending_with_credential_authority(
                tx,
                origin,
                &plan.intents,
                now_ms,
                RetireDebtContext {
                    parent: retiring_parent,
                    guard_row: None,
                    known_debt_ids,
                },
                seal_credential,
            )
            .await
            .map_err(debt_writer_error)?;
        for debt_key in &self.pool_claim_guards_to_activate {
            writer
                .activate_pool_claim_guard_on_abort(tx, debt_key, None, now_ms)
                .await
                .map_err(debt_writer_error)?;
        }
        Ok((expected, plan.no_effect))
    }
}

pub(in crate::store) async fn retirement_inventory(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    parent: &Document,
    retire: &Origin,
    mut prefetch: Option<&mut RetirePrefetch>,
) -> Result<RetirementInventory, RetirementApplyError> {
    use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
    let mut sandbox: Sandbox = decode(parent, "record")?;
    if sandbox.lifecycle.runtime_provision.is_some() {
        crate::store::work_schema::hydrate_sandbox_operation(&mut sandbox, parent)
            .map_err(invalid)?;
    }
    let database = store.client.database(&store.sandboxes.namespace().db);
    let mut inventory = RetirementInventory::default();
    let mut historical = super::transaction::HistoricalObligations::default();
    let mut prepared_predecessor = false;
    let mut adopted_pool_claim = None;
    // Only a debt from the original lease-less U4 release identifies the
    // exact historical inventory. Its key IDs carry no provider identity.
    let slot_released = readable(
        boolean(parent.get("owner_slot_released"), StoredNull::IsMalformed),
        invalid("retirement owner slot release is malformed"),
    )?;
    let migrated_release = (slot_released == Some(true)
        && sandbox.status == layer2_core::sandbox::SandboxStatus::Failed
        && parent
            .get("op_lease")
            .is_none_or(|lease| *lease == Bson::Null))
    .then(|| sandbox.work.next_fence.checked_sub(1))
    .flatten();

    let earlier_rows = match prefetch.as_mut() {
        Some(prefetch) => std::mem::take(&mut prefetch.outbox_debts),
        None => load_earlier_debts(&database, tx, retire).await?,
    };
    let mut known_debt_ids = BTreeSet::new();
    for row in earlier_rows {
        let kind: CompensationDebtKind = decode(&row, "kind")?;
        let reference =
            super::transaction::inherited_reference(store, tx, &row, retire, kind).await?;
        known_debt_ids.insert(reference.key.clone());
        let fence = reference.origin_fence;
        if kind == CredentialRevoke
            && row
                .get_document("payload")
                .is_ok_and(|p| p.contains_key("mint_op_id"))
            && readable(
                text(row.get("resource_id"), StoredNull::IsMalformed),
                invalid("retirement predecessor debt has inconsistent identity"),
            )? == Some(retire.sandbox_id.as_str())
        {
            if inventory.mint_guard.is_some() {
                return Err(invalid("retirement predecessor mint authority conflicts"));
            }
            let (guard, prepared) = mint::capture_guard(parent, retire, &row, reference)?;
            inventory.mint_guard = Some(guard);
            inventory.mint_guard_row = Some(row);
            prepared_predecessor = prepared;
            continue;
        }
        match kind {
            CredentialRevoke => inventory.prior_credential.push(reference),
            ChannelUnbind => inventory.prior_channel.push(reference),
            HomeStorageRelease => inventory.prior_home.push(reference),
            CompensationDebtKind::PoolClaimCleanup => {
                match prior_pool_claim(store, tx, &row, retire, fence).await? {
                    PriorPoolClaim::GuardPending(debt_key) => {
                        if let Some(prefetch) = prefetch.as_deref_mut() {
                            prefetch.pool_claim_guards_to_activate.push(debt_key);
                        } else {
                            inventory.pool_claim_guards_to_activate.push(debt_key);
                        }
                    }
                    PriorPoolClaim::Pending | PriorPoolClaim::Settled => {}
                    PriorPoolClaim::Adopted(claim) => {
                        if adopted_pool_claim.replace(claim).is_some() {
                            return Err(invalid(
                                "multiple adopted pool claims for the original Home",
                            ));
                        }
                    }
                }
                continue;
            }
        }
        historical.record(&row, kind, migrated_release == Some(fence))?;
    }
    inventory.known_debt_ids = Some(known_debt_ids);

    let issuance = match prefetch.as_mut() {
        Some(prefetch) => prefetch.issuance.take(),
        None => database
            .collection::<Document>("sandbox_credential_issuance")
            .find_one(doc! { "_id": retire.sandbox_id.as_str() })
            .session(&mut *tx)
            .await
            .map_err(RetirementApplyError::Driver)?,
    };
    mint::require_accounted_marker(
        parent,
        issuance.is_some() || historical.original_mint || prepared_predecessor,
    )?;

    let mut issuance_authority = None;
    if let Some(row) = issuance {
        let issuance =
            crate::store::sandbox_credentials::decode_issuance_record(row).map_err(invalid)?;
        if issuance.owner != retire.owner_id
            || issuance.sandbox_id != retire.sandbox_id
            || !sandbox.credential.source.is_managed()
        {
            return Err(invalid(
                "retirement credential issuance disagrees with its recorded custody",
            ));
        }
        match &issuance.identity {
            IssuanceIdentity::Prepared {
                provider_identity: issuer,
                request_digest,
            } => {
                issuance_authority = Some((issuance.generation, issuer.clone()));
                let mint = CredentialTarget::Mint {
                    mint_op_id: issuance.operation_id.clone(),
                    provider_identity: issuer.clone(),
                    request_digest: request_digest.clone(),
                };
                inventory
                    .credential_authority
                    .record(&sandbox, &issuance, issuer, request_digest);
                if !historical.credential.contains(&mint) {
                    inventory.credential.push(mint);
                }
            }
            IssuanceIdentity::LegacyUnobserved if !historical.unobserved_mint => {
                return Err(invalid("unobserved historical mint has no migration debt"));
            }
            IssuanceIdentity::LegacyUnobserved => {}
        }
    }
    let mut keys: BTreeSet<_> = sandbox
        .credential
        .current
        .iter()
        .chain(&sandbox.credential.pending)
        .map(|authority| {
            (
                authority.provider_key_id.clone(),
                Some(authority.generation),
            )
        })
        .chain(
            sandbox
                .credential
                .revoke_debt
                .iter()
                .map(|debt| (debt.provider_key_id.clone(), None)),
        )
        .filter(|_| sandbox.credential.source.is_managed())
        .collect();
    if sandbox.credential.source.is_managed() {
        let prefetched = prefetch.as_mut().map(|prefetch| {
            (
                std::mem::take(&mut prefetch.credentials),
                std::mem::take(&mut prefetch.revocations),
            )
        });
        inventory
            .credential_authority
            .collect_keys(&database, tx, retire, &mut keys, prefetched)
            .await?;
    }
    let mut generations_by_key = BTreeMap::new();
    for (key, _) in keys.iter().filter(|(_, generation)| generation.is_some()) {
        *generations_by_key.entry(key.as_str()).or_insert(0) += 1;
    }
    for (key, generation) in &keys {
        let generation_count = generations_by_key.get(key.as_str()).copied().unwrap_or(0);
        if generation.is_none() && generation_count == 1 {
            continue;
        }
        let Some((_, issuer)) = issuance_authority
            .as_ref()
            .filter(|(issued, _)| *generation == Some(*issued))
        else {
            if historical.covers_credential_key(key, *generation, generation_count) {
                continue;
            }
            return Err(invalid(
                "managed key has no exact original issuer authority",
            ));
        };
        let target = CredentialTarget::Key {
            provider_identity: issuer.clone(),
            provider_key_id: key.clone(),
        };
        if !historical.credential.contains(&target) {
            inventory.credential_authority.bind_key(&target);
            inventory.credential.push(target);
        }
    }
    if !sandbox.credential.source.is_managed() {
        crate::store::sandbox_credentials::custody::finalize_supplied_retirement_custody(
            tx, &database, &sandbox,
        )
        .await
        .map_err(debt_writer_error)?;
    }
    let detached = detached_home::unpublished(parent, &sandbox, adopted_pool_claim.as_deref())?;
    inventory.home = historical.unpaid_homes(&sandbox, detached.as_ref(), parent)?;
    Ok(inventory)
}

fn decode<T: serde::de::DeserializeOwned>(
    row: &Document,
    field: &str,
) -> Result<T, RetirementApplyError> {
    bson::deserialize_from_bson(
        row.get(field)
            .cloned()
            .ok_or_else(|| invalid(format!("missing retirement field {field}")))?,
    )
    .map_err(invalid)
}

async fn load_earlier_debts(
    database: &mongodb::Database,
    tx: &mut ClientSession,
    retire: &Origin,
) -> Result<Vec<Document>, RetirementApplyError> {
    let mut cursor = database
        .collection::<Document>("outbox_debts")
        .find(doc! {
            "sandbox_id": retire.sandbox_id.as_str(),
            "owner_id": retire.owner_id.as_str(),
        })
        .session(&mut *tx)
        .await
        .map_err(RetirementApplyError::Driver)?;
    let mut rows = Vec::new();
    while let Some(row) = cursor
        .next(&mut *tx)
        .await
        .transpose()
        .map_err(RetirementApplyError::Driver)?
    {
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests;
