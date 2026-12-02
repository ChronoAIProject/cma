//! Inventory captured in the same session as the retirement seal.
use super::transaction::child_error as invalid;
use super::{debt_writer_error, MongoSandboxStore};
use crate::sandbox::{CredentialIssuance, IssuanceIdentity};
use crate::store::sandbox_transactions::ApplyError as RetirementApplyError;
use layer2_core::sandbox::Sandbox;
use layer2_core::CompensationDebtKind;
use mongodb::{
    bson::{self, doc, Bson, Document},
    ClientSession,
};
use std::collections::{BTreeMap, BTreeSet};

use crate::store::outbox_debts::{
    CredentialTarget, DebtRef, DebtWriter, ExpectedDebtGroup, ExpectedDebtGroups, GuardRef,
    HomeReleaseTarget, Origin, PendingIntent, RetirementNoEffectProof, UnbindTarget,
};

/// Inventory is read after fencing the parent, in the session that disables
/// the corresponding local authorities. Earlier obligations keep their keys.
#[derive(Default)]
pub(in crate::store) struct RetirementInventory {
    pub credential: Vec<CredentialTarget>,
    pub mint_guard: Option<GuardRef>,
    pub channels: Vec<UnbindTarget>,
    pub home: Vec<HomeReleaseTarget>,
    pub prior_credential: Vec<DebtRef>,
    pub prior_channel: Vec<DebtRef>,
    pub prior_home: Vec<DebtRef>,
}

struct DebtPlan<'a> {
    origin: &'a Origin,
    intents: Vec<PendingIntent>,
    no_effect: Vec<RetirementNoEffectProof>,
}

pub(in crate::store) fn validate_expected_debts(
    origin: &Origin,
    expected: &ExpectedDebtGroups,
) -> Result<(), RetirementApplyError> {
    use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
    for (kind, group) in [
        (CredentialRevoke, &expected.credential),
        (ChannelUnbind, &expected.channel),
        (HomeStorageRelease, &expected.home),
    ] {
        let admitted_key = origin.debt_key(kind);
        let valid = match group {
            ExpectedDebtGroup::NoEffect { evidence_id } => {
                evidence_id == &no_effect_id(origin, kind)
            }
            ExpectedDebtGroup::Debts { debts } => {
                let keys: BTreeSet<_> = debts.iter().map(|debt| &debt.key).collect();
                !debts.is_empty()
                    && keys.len() == debts.len()
                    && debts.iter().all(|debt| {
                        debt.kind == kind
                            && (debt.key != admitted_key || debt.origin_fence == origin.op_fence)
                    })
            }
        };
        if !valid {
            return Err(invalid(
                "retirement expected debts disagree with the admitted operation",
            ));
        }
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
    ) -> Result<(ExpectedDebtGroups, Vec<RetirementNoEffectProof>), RetirementApplyError> {
        use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
        let writer = store.outbox_debts();
        let mut plan = DebtPlan {
            origin,
            intents: Vec::with_capacity(3),
            no_effect: Vec::new(),
        };
        let mut credential_refs = self.prior_credential;
        let credential_intent = if let Some(guard) = self.mint_guard {
            credential_refs.extend(
                writer
                    .transfer_mint_guard(tx, &guard, origin, &self.credential, now_ms)
                    .await
                    .map_err(debt_writer_error)?
                    .debts,
            );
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
        writer
            .upsert_pending(tx, origin, &plan.intents, now_ms)
            .await
            .map_err(debt_writer_error)?;
        Ok((expected, plan.no_effect))
    }
}

pub(super) async fn retirement_inventory(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    parent: &Document,
    retire: &Origin,
) -> Result<RetirementInventory, RetirementApplyError> {
    use crate::store::outbox_debts::DebtResource;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
    let mut sandbox: Sandbox = decode(parent, "record")?;
    if sandbox.lifecycle.runtime_provision.is_some() {
        crate::store::work_schema::hydrate_sandbox_operation(&mut sandbox, parent)
            .map_err(invalid)?;
    }
    let database = store.client.database(&store.sandboxes.namespace().db);
    let mut inventory = RetirementInventory::default();
    let mut historical = super::transaction::HistoricalObligations::default();
    // Only a debt from the original lease-less U4 release identifies the
    // exact historical inventory. Its key IDs carry no provider identity.
    let migrated_release = (parent.get_bool("owner_slot_released").ok() == Some(true)
        && sandbox.status == layer2_core::sandbox::SandboxStatus::Failed
        && parent
            .get("op_lease")
            .is_none_or(|lease| *lease == Bson::Null))
    .then(|| sandbox.work.next_fence.checked_sub(1))
    .flatten();

    let mut earlier = database
        .collection::<Document>("outbox_debts")
        .find(doc! {
            "sandbox_id": retire.sandbox_id.as_str(),
            "owner_id": retire.owner_id.as_str(),
        })
        .session(&mut *tx)
        .await
        .map_err(RetirementApplyError::Driver)?;
    while let Some(row) = earlier
        .next(&mut *tx)
        .await
        .transpose()
        .map_err(RetirementApplyError::Driver)?
    {
        let kind: CompensationDebtKind = decode(&row, "kind")?;
        let reference =
            super::transaction::inherited_reference(store, tx, &row, retire, kind).await?;
        let fence = reference.origin_fence;
        let key = &reference.key;
        if kind == CredentialRevoke
            && row
                .get_document("payload")
                .is_ok_and(|p| p.contains_key("mint_op_id"))
            && row.get_str("resource_id").ok() == Some(retire.sandbox_id.as_str())
        {
            let predecessor_op = row.get_str("op_id").map_err(invalid)?;
            let current: Option<ActiveOpLease> = parent
                .get("op_lease")
                .filter(|value| **value != Bson::Null)
                .cloned()
                .map(bson::deserialize_from_bson)
                .transpose()
                .map_err(invalid)?;
            let write_fence = current
                .as_ref()
                .filter(|lease| {
                    lease.op_id == predecessor_op
                        && matches!(
                            lease.op_kind,
                            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
                        )
                })
                .map_or(fence, |lease| lease.op_fence);
            let origin = Origin {
                resource: DebtResource::Sandbox(retire.sandbox_id.clone()),
                sandbox_id: retire.sandbox_id.clone(),
                owner_id: retire.owner_id.clone(),
                op_id: predecessor_op.into(),
                op_fence: fence,
                write_fence,
            };
            let mint_key = origin.key_tree().credential_issuance_key();
            if origin.debt_key(CredentialRevoke) != *key
                || row
                    .get_document("payload")
                    .map_err(invalid)?
                    .get_str("mint_op_id")
                    .ok()
                    != Some(mint_key.as_str())
                || inventory.mint_guard.is_some()
            {
                return Err(invalid("retirement predecessor mint authority conflicts"));
            }
            inventory.mint_guard = Some(GuardRef {
                origin,
                debt_key: key.to_owned(),
                mint_key,
            });
            continue;
        }
        historical.record(&row, kind, migrated_release == Some(fence))?;
        match kind {
            CredentialRevoke => inventory.prior_credential.push(reference),
            ChannelUnbind => inventory.prior_channel.push(reference),
            HomeStorageRelease => inventory.prior_home.push(reference),
        }
    }

    let mut issuance_authority = None;
    if let Some(row) = database
        .collection::<Document>("sandbox_credential_issuance")
        .find_one(doc! { "_id": retire.sandbox_id.as_str() })
        .session(&mut *tx)
        .await
        .map_err(RetirementApplyError::Driver)?
    {
        let issuance: CredentialIssuance = decode(&row, "record")?;
        if issuance.owner != retire.owner_id
            || issuance.sandbox_id != retire.sandbox_id
            || !sandbox.credential.source.is_managed()
        {
            return Err(invalid(
                "retirement credential issuance disagrees with its recorded custody",
            ));
        }
        match issuance.identity {
            IssuanceIdentity::Prepared {
                provider_identity: issuer,
                request_digest,
            } => {
                issuance_authority = Some((issuance.generation, issuer.clone()));
                let mint = CredentialTarget::Mint {
                    mint_op_id: issuance.operation_id,
                    provider_identity: issuer,
                    request_digest,
                };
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
        for name in [
            crate::store::sandbox_credentials::SANDBOX_CREDENTIALS,
            crate::store::sandbox_credentials::SANDBOX_CREDENTIAL_REVOCATIONS,
        ] {
            let mut rows = database
                .collection::<Document>(name)
                .find(doc! { "sandbox_id": retire.sandbox_id.as_str() })
                .projection(doc! { "owner": 1, "provider_key_id": 1, "generation": 1 })
                .session(&mut *tx)
                .await
                .map_err(RetirementApplyError::Driver)?;
            while let Some(row) = rows
                .next(&mut *tx)
                .await
                .transpose()
                .map_err(RetirementApplyError::Driver)?
            {
                if row.get_str("owner").ok() != Some(retire.owner_id.as_str()) {
                    return Err(invalid("retirement credential custody crosses owner"));
                }
                let generation = row
                    .contains_key("generation")
                    .then(|| super::transaction::positive_integer(&row, "generation"))
                    .transpose()?;
                keys.insert((
                    row.get_str("provider_key_id").map_err(invalid)?.into(),
                    generation,
                ));
            }
        }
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
            inventory.credential.push(target);
        }
    }
    inventory.home = historical.unpaid_homes(&sandbox)?;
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

pub(super) async fn close_agents(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    origin: &Origin,
    at: &str,
    lease: &Document,
) -> Result<(), RetirementApplyError> {
    use crate::store::agent_commands::records::{
        CommandCutoff, CommandSettlementTarget, Interrupted,
    };
    use crate::store::agents::read_agent;
    use crate::store::sandbox_events::append_in_transaction;
    use layer2_core::sandbox::SandboxEventKind;

    let mut agents = store
        .agents
        .find(doc! {
            "sandbox_id": origin.sandbox_id.as_str(), "status": {"$ne": "deleted"},
        })
        .session(&mut *tx)
        .await
        .map_err(RetirementApplyError::Driver)?;
    while let Some(row) = agents
        .next(&mut *tx)
        .await
        .transpose()
        .map_err(RetirementApplyError::Driver)?
    {
        let current = read_agent(&row).map_err(RetirementApplyError::Domain)?;
        super::transaction::child_status_fields(&row, origin, "deleted")?;
        let (mut next, mut logs) = crate::sandbox::native_retire::terminal_agent(&current, at)
            .map_err(RetirementApplyError::Domain)?;
        crate::store::agent_conversation_store::checkpoint::finish_published_text(
            &row, &current, &mut next, &mut logs,
        )
        .map_err(RetirementApplyError::Domain)?;
        let prepared = super::prepare_terminal_log(store, tx, &row, &current, &next, &logs).await?;
        let mut fields = crate::store::agents::agent_replacement_fields(&next)
            .map_err(RetirementApplyError::Domain)?;
        fields.insert(
            "last_seq",
            i64::try_from(next.conversation.last_seq).map_err(invalid)?,
        );
        fields.insert("agent_log_integrity_v1", prepared.integrity);
        let fence = super::transaction::preempt_resource(
            &store.agents,
            tx,
            current.id.as_str(),
            lease,
            doc! { "$set": fields },
        )
        .await?;
        store
            .agent_log
            .clone_with_type::<bson::RawDocumentBuf>()
            .insert_many(prepared.documents)
            .ordered(true)
            .session(&mut *tx)
            .await
            .map_err(RetirementApplyError::Driver)?;
        store
            .settle_unfinished(
                tx,
                CommandSettlementTarget {
                    previous_agent: &current,
                    op_id: &origin.op_id,
                    op_fence: fence,
                },
                CommandCutoff {
                    event_cursor: next.conversation.last_seq,
                    at,
                },
                Interrupted,
            )
            .await
            .map_err(|error| match error {
                crate::store::agent_commands::ApplyError::Driver(error) => {
                    RetirementApplyError::Driver(error)
                }
                crate::store::agent_commands::ApplyError::Domain(error) => invalid(error),
            })?;
        super::child_write::settle_retired_agent(store, tx, &next, lease, fence).await?;
        append_in_transaction(
            store,
            tx,
            &origin.sandbox_id,
            at.into(),
            SandboxEventKind::AgentDeleted {
                agent_id: current.id,
            },
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
