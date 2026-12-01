//! Inventory captured in the same session as the retirement seal.
use super::{MongoSandboxStore, SandboxStoreError};
use crate::sandbox::{CredentialIssuance, IssuanceIdentity};
use crate::store::sandbox_transactions::ApplyError as RetirementApplyError;
use layer2_core::sandbox::{Sandbox, SandboxHome};
use layer2_core::CompensationDebtKind;
use mongodb::{
    bson::{self, doc, Bson, Document},
    ClientSession,
};

use crate::store::outbox_debts::{
    CredentialTarget, DebtRef, DebtWriter, ExpectedDebtGroup, ExpectedDebtGroups, GuardRef,
    HomeTarget, Origin, PendingIntent, RetirementNoEffectProof, UnbindTarget, WriterError,
};

/// Inventory is read after fencing the parent, in the session that disables
/// the corresponding local authorities. Earlier obligations keep their keys.
#[derive(Default)]
pub(in crate::store) struct RetirementInventory {
    pub credential: Vec<CredentialTarget>,
    pub mint_guard: Option<GuardRef>,
    pub channels: Vec<UnbindTarget>,
    pub home: Option<HomeTarget>,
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
                let keys: std::collections::BTreeSet<_> =
                    debts.iter().map(|debt| &debt.key).collect();
                !debts.is_empty()
                    && keys.len() == debts.len()
                    && debts.iter().all(|debt| {
                        debt.kind == kind
                            && debt.origin_fence <= origin.op_fence
                            && (debt.origin_fence == origin.op_fence) == (debt.key == admitted_key)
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
                self.home
                    .map(|home| PendingIntent::HomeStorageRelease(Box::new(home))),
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

pub(in crate::store) fn debt_writer_error(error: WriterError) -> RetirementApplyError {
    match error {
        WriterError::Mongo(error) => RetirementApplyError::Driver(error),
        WriterError::StaleFence | WriterError::Superseded => {
            RetirementApplyError::Domain(SandboxStoreError::Conflict)
        }
        error => RetirementApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())),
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
    let sandbox: Sandbox = decode(parent, "record")?;
    let database = store.client.database(&store.sandboxes.namespace().db);
    let mut inventory = RetirementInventory::default();

    let mut earlier = database
        .collection::<Document>("outbox_debts")
        .find(doc! {
            "sandbox_id": retire.sandbox_id.as_str(),
            "owner_id": retire.owner_id.as_str(),
        })
        .session(&mut *tx)
        .await
        .map_err(RetirementApplyError::Driver)?;
    let mut provider_identity = None;
    while let Some(row) = earlier
        .next(&mut *tx)
        .await
        .transpose()
        .map_err(RetirementApplyError::Driver)?
    {
        let fence = u64::try_from(row.get_i64("op_fence").map_err(invalid)?).map_err(invalid)?;
        let kind: CompensationDebtKind = decode(&row, "kind")?;
        let key = row.get_str("_id").map_err(invalid)?;
        if fence >= retire.op_fence || row.get_str("debt_key").ok() != Some(key) {
            return Err(invalid(
                "retirement predecessor debt has inconsistent identity",
            ));
        }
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
            if origin.debt_key(CredentialRevoke) != key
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
            provider_identity = row
                .get_document("prepared")
                .ok()
                .and_then(|prepared| prepared.get_str("provider_identity").ok())
                .map(str::to_owned);
            inventory.mint_guard = Some(GuardRef {
                origin,
                debt_key: key.to_owned(),
                mint_key,
            });
            continue;
        }
        let reference = DebtRef {
            key: key.into(),
            kind,
            origin_fence: fence,
        };
        match kind {
            CredentialRevoke => inventory.prior_credential.push(reference),
            ChannelUnbind => inventory.prior_channel.push(reference),
            HomeStorageRelease => inventory.prior_home.push(reference),
        }
    }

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
                if provider_identity
                    .as_ref()
                    .is_some_and(|known| known != &issuer)
                {
                    return Err(invalid("retirement issuer authority conflicts"));
                }
                provider_identity = Some(issuer.clone());
                inventory.credential.push(CredentialTarget::Mint {
                    mint_op_id: issuance.operation_id,
                    provider_identity: issuer,
                    request_digest,
                });
            }
            IssuanceIdentity::LegacyUnobserved if inventory.prior_credential.is_empty() => {
                return Err(invalid("unobserved historical mint has no migration debt"));
            }
            IssuanceIdentity::LegacyUnobserved => {}
        }
    }
    for key in sandbox
        .credential
        .current
        .iter()
        .chain(&sandbox.credential.pending)
        .map(|authority| &authority.provider_key_id)
        .chain(
            sandbox
                .credential
                .revoke_debt
                .iter()
                .map(|debt| &debt.provider_key_id),
        )
        .filter(|_| sandbox.credential.source.is_managed())
    {
        let issuer = provider_identity
            .clone()
            .ok_or_else(|| invalid("managed key has no exact issuer authority"))?;
        inventory.credential.push(CredentialTarget::Key {
            provider_identity: issuer,
            provider_key_id: key.clone(),
        });
    }
    match sandbox.lifecycle.home.as_deref() {
        Some(home) if !home.released => inventory.home = original_home_target(home)?,
        _ => {}
    }
    if inventory.home.is_none()
        && inventory.prior_home.is_empty()
        && (sandbox.runtime.is_some()
            || sandbox.lifecycle.suspended_runtime.is_some()
            || sandbox.lifecycle.runtime_provision.is_some()
            || sandbox
                .lifecycle
                .home
                .as_ref()
                .is_some_and(|home| !home.released)
            || !sandbox.lifecycle.superseded_homes.is_empty())
    {
        return Err(invalid("original home authority is unavailable"));
    }
    Ok(inventory)
}

fn original_home_target(home: &SandboxHome) -> Result<Option<HomeTarget>, RetirementApplyError> {
    let Some(receipt) = &home.receipt else {
        return Ok(None);
    };
    let Some(native) = &receipt.native_authority else {
        return Ok(None);
    };
    let name = native
        .claim
        .sandbox_name
        .as_ref()
        .ok_or_else(|| invalid("native allocation has no admitted member name"))?;
    Ok(Some(HomeTarget {
        allocation_id: name.clone(),
        allocation_uid: native.sandbox_uid.clone(),
        home: home.request.clone(),
        receipt: home.receipt.clone(),
    }))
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

fn invalid(error: impl std::fmt::Display) -> RetirementApplyError {
    RetirementApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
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
        let fence = super::transaction::preempt_child(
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
