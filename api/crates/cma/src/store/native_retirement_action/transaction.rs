use super::*;
use crate::sandbox::native_retire::{
    original_home_targets, original_native_runtime_id, retirement_home_payload_covers,
};
use crate::store::outbox_debts::{
    decode_migrated_credential, verify_stored_identity, CredentialTarget, DebtPayload,
    HomeReleaseTarget, Origin, PoolClaimCleanupPayload, POOL_CLAIM_ADOPTED_EVIDENCE,
};
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{preempt_with_fence, GuardedWriteError, PreemptionOutcome};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{SandboxEventKind, WorkspaceStatus};
use layer2_core::WorkspaceId;
use layer2_core::{CompensationDebtKind, DeterministicKeyTree, OutboxStatus};
use mongodb::bson::Bson;
use mongodb::Collection;
use std::collections::BTreeSet;

mod attempts;
mod reconciliation;
pub(super) use attempts::{RetirementAttemptError, RetirementTransactionStart};

pub(super) fn positive_integer(row: &Document, field: &str) -> Result<u64, ApplyError> {
    let value = match row.get(field) {
        Some(Bson::Int32(value)) => i64::from(*value),
        Some(Bson::Int64(value)) => *value,
        _ => return Err(child_error(format!("invalid integer field {field}"))),
    };
    u64::try_from(value)
        .ok()
        .filter(|value| *value != 0)
        .ok_or_else(|| child_error(format!("invalid positive integer field {field}")))
}

pub(super) async fn inherited_reference(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    row: &Document,
    retire: &Origin,
    kind: layer2_core::CompensationDebtKind,
) -> Result<crate::store::outbox_debts::DebtRef, ApplyError> {
    use crate::store::outbox_debts::DebtRef;
    use layer2_core::DeterministicKeyTree;

    let invalid = || child_error("retirement predecessor debt has inconsistent identity");
    let key = row.get_str("_id").map_err(child_error)?;
    let fence = positive_integer(row, "op_fence")?;
    if row.get_str("owner_id").ok() != Some(retire.owner_id.as_str())
        || row.get_str("sandbox_id").ok() != Some(retire.sandbox_id.as_str())
        || row.get_str("debt_key").ok() != Some(key)
    {
        return Err(invalid());
    }
    let expected = match (
        row.get("resource_kind"),
        row.get("resource_id"),
        row.get("op_id"),
    ) {
        // Historical rows have no operation ID. Debt keys use the resource,
        // kind, and fence for both historical and native rows.
        (None, None, None) => DeterministicKeyTree::new(retire.sandbox_id.as_str(), "", fence)
            .compensation_debt_key(kind),
        (Some(Bson::String(resource)), Some(Bson::String(id)), Some(Bson::String(op_id))) => {
            if [id, op_id]
                .into_iter()
                .any(|value| value.trim().is_empty() || value.chars().any(char::is_control))
            {
                return Err(invalid());
            }
            match resource.as_str() {
                "sandbox" if id == retire.sandbox_id.as_str() && fence < retire.op_fence => {}
                "workspace" | "agent" => {
                    if kind != layer2_core::CompensationDebtKind::ChannelUnbind {
                        return Err(invalid());
                    }
                    let collection = if resource == "workspace" {
                        &store.workspaces
                    } else {
                        &store.agents
                    };
                    let child = collection
                        .find_one(doc! { "_id": id })
                        .session(&mut *tx)
                        .await
                        .map_err(ApplyError::Driver)?
                        .ok_or_else(invalid)?;
                    if child.get_str("owner").ok() != Some(retire.owner_id.as_str())
                        || child.get_str("sandbox_id").ok() != Some(retire.sandbox_id.as_str())
                    {
                        return Err(invalid());
                    }
                }
                _ => return Err(invalid()),
            }
            DeterministicKeyTree::new(id.as_str(), op_id.as_str(), fence)
                .compensation_debt_key(kind)
        }
        _ => return Err(invalid()),
    };
    if key != expected {
        return Err(invalid());
    }
    Ok(DebtRef {
        key: key.into(),
        kind,
        origin_fence: fence,
    })
}

pub(super) fn child_error(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

pub(super) enum PriorPoolClaim {
    Pending,
    Settled,
    Adopted(Box<AdoptedPoolClaim>),
}

pub(super) struct AdoptedPoolClaim {
    pub(super) op_id: String,
    pub(super) fence: u64,
    pub(super) payload: PoolClaimCleanupPayload,
}

pub(super) async fn prior_pool_claim(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    row: &Document,
    retire: &Origin,
    fence: u64,
) -> Result<PriorPoolClaim, ApplyError> {
    let invalid = || child_error("retirement predecessor pool claim cleanup is inconsistent");
    verify_stored_identity(row).map_err(child_error)?;
    let op_id = row.get_str("op_id").map_err(child_error)?;
    let payload: PoolClaimCleanupPayload = mongodb::bson::deserialize_from_document(
        row.get_document("payload").map_err(child_error)?.clone(),
    )
    .map_err(child_error)?;
    let claim_key =
        DeterministicKeyTree::new(retire.sandbox_id.as_str(), op_id, fence).pool_claim_lease_key();
    if row.get_str("resource_kind").ok() != Some("sandbox")
        || payload.sandbox_id != retire.sandbox_id.as_str()
        || payload.claim_key != claim_key.as_str()
        || (payload.is_prepared_refill
            && retire.owner_id.as_str() != layer2_core::warm_pool::SYSTEM_WARM_POOL_OWNER_ID)
        || [
            Some(payload.pool_id.as_str()),
            Some(payload.claim_name.as_str()),
            payload.last_known_sandbox_name.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|value| value.trim().is_empty() || value.chars().any(char::is_control))
    {
        return Err(invalid());
    }
    if row.get_str("status").map_err(child_error)? == OutboxStatus::Settled.as_str() {
        if store
            .outbox_debts()
            .reference_settled(tx, row, None)
            .await
            .map_err(super::debt_writer_error)?
        {
            return Ok(
                if row
                    .get_document("settlement")
                    .ok()
                    .and_then(|settlement| settlement.get_str("evidence_id").ok())
                    == Some(POOL_CLAIM_ADOPTED_EVIDENCE)
                {
                    PriorPoolClaim::Adopted(Box::new(AdoptedPoolClaim {
                        op_id: op_id.to_owned(),
                        fence,
                        payload,
                    }))
                } else {
                    PriorPoolClaim::Settled
                },
            );
        }
    } else if !row.contains_key("settlement") {
        return Ok(PriorPoolClaim::Pending);
    }
    Err(invalid())
}

pub(in crate::store) fn slot_release_origin(
    parent: &Document,
    fresh: &crate::sandbox::native_retire::RetirementReceipt,
) -> Result<Document, ApplyError> {
    let invalid = || child_error("owner slot release authority is inconsistent");
    let stored = parent.get("owner_slot_release_origin");
    let acknowledged = parent.get("quota_release_acknowledgement");
    let released = match parent.get("owner_slot_released") {
        Some(Bson::Boolean(value)) => *value,
        None => false,
        _ => return Err(invalid()),
    };
    let (op_id, fence) = match (released, stored) {
        (false, None) if acknowledged.is_none() => (Bson::from(&fresh.op_id), fresh.op_fence),
        (true, Some(Bson::Document(origin))) => {
            let op_id = origin
                .get("op_id")
                .filter(|value| valid_release_op(value))
                .ok_or_else(invalid)?;
            (op_id.clone(), positive_integer(origin, "op_fence")?)
        }
        (true, None) if parent.get_str("status").ok() == Some("failed") => {
            if let Some(Bson::Document(_)) = parent.get("op_lease") {
                let lease: ActiveOpLease =
                    mongodb::bson::deserialize_from_bson(parent["op_lease"].clone())
                        .map_err(child_error)?;
                if !matches!(
                    lease.op_kind,
                    MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
                ) {
                    return Err(invalid());
                }
                let fence = super::retirement_origin_fence(parent, &lease)?;
                (Bson::String(lease.op_id), fence)
            } else {
                let work = parent
                    .get_document("record")
                    .and_then(|row| row.get_document("work"))
                    .map_err(child_error)?;
                let fence = positive_integer(work, "next_fence")?
                    .checked_sub(1)
                    .filter(|fence| *fence > 0)
                    .ok_or_else(invalid)?;
                (Bson::Null, fence)
            }
        }
        _ => return Err(invalid()),
    };
    if !valid_release_op(&op_id) || fence == 0 {
        return Err(invalid());
    }
    if let Some(ack) = acknowledged {
        let ack = ack.as_document().ok_or_else(invalid)?;
        if ack.get("op_id") != Some(&op_id) || positive_integer(ack, "origin_fence")? != fence {
            return Err(invalid());
        }
    }
    Ok(doc! { "op_id": op_id, "op_fence": i64::try_from(fence).map_err(child_error)? })
}

fn valid_release_op(value: &Bson) -> bool {
    matches!(value, Bson::Null)
        || value
            .as_str()
            .is_some_and(|id| !id.trim().is_empty() && !id.chars().any(char::is_control))
}

fn close_agents_boxed<'a, 'session>(
    store: &'a MongoSandboxStore,
    scope: &'a mut TransactionScope<'session>,
    origin: &'a Origin,
    at: &'a str,
    lease: &'a Document,
) -> futures_util::future::BoxFuture<'a, Result<(), ApplyError>> {
    Box::pin(super::capture::close_agents(
        store, scope, origin, at, lease,
    ))
}

pub(super) async fn close_hierarchy(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    origin: &Origin,
    at: &str,
    now_ms: i64,
    member: &str,
) -> Result<(), ApplyError> {
    let lease = ActiveOpLease::successor(
        None,
        origin.op_id.clone(),
        MajorOpKind::RetireSandbox,
        member.into(),
        now_ms,
    )
    .ok_or_else(|| child_error("invalid retirement child lease"))?;
    let lease = mongodb::bson::serialize_to_document(&lease).map_err(child_error)?;
    close_agents_boxed(store, scope, origin, at, &lease).await?;
    scope
        .close_retirement_workspaces(store, origin, at, &lease)
        .await
}

pub(in crate::store) async fn close_workspaces_and_worktrees(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    origin: &Origin,
    at: &str,
    lease: &Document,
) -> Result<(), ApplyError> {
    for (collection, is_workspace) in [(&store.worktrees, false), (&store.workspaces, true)] {
        let mut rows = collection
            .find(doc! { "sandbox_id": origin.sandbox_id.as_str(), "status": { "$ne": "removed" } })
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?;
        while let Some(row) = rows
            .next(&mut *tx)
            .await
            .transpose()
            .map_err(ApplyError::Driver)?
        {
            let id = row.get_str("_id").map_err(child_error)?;
            let update = child_status_fields(&row, origin, "removed")?;
            let fields = if is_workspace {
                let mut workspace =
                    crate::store::workspaces::read_workspace(&row).map_err(ApplyError::Domain)?;
                workspace.revision =
                    u64::try_from(update.get_i64("revision").map_err(child_error)?)
                        .map_err(child_error)?;
                workspace.status = WorkspaceStatus::Removed;
                workspace.removed_at = Some(at.into());
                workspace.failed = None;
                workspace.work.reset_schedule(at.into());
                crate::store::workspaces::workspace_replacement_fields(&workspace)
                    .map_err(ApplyError::Domain)?
            } else {
                update
            };
            preempt_resource(collection, tx, id, lease, doc! { "$set": fields }).await?;
            if is_workspace {
                crate::store::sandbox_events::append_in_transaction(
                    store,
                    tx,
                    &origin.sandbox_id,
                    at.into(),
                    SandboxEventKind::WorkspaceRemoved {
                        workspace_id: WorkspaceId(id.into()),
                    },
                )
                .await?;
            }
        }
    }
    Ok(())
}

pub(super) fn child_status_fields(
    row: &Document,
    origin: &Origin,
    status: &str,
) -> Result<Document, ApplyError> {
    let record = row.get_document("record").map_err(child_error)?;
    if row.get_str("owner").ok() != Some(origin.owner_id.as_str())
        || record.get_str("owner").ok() != Some(origin.owner_id.as_str())
        || record.get_str("sandbox_id").ok() != Some(origin.sandbox_id.as_str())
        || row.get("_id") != record.get("id")
        || row.get("status") != record.get("status")
        || row.get("revision") != record.get("revision")
    {
        return Err(child_error("retirement child lineage disagrees"));
    }
    let revision = row
        .get_i64("revision")
        .map_err(child_error)?
        .checked_add(1)
        .ok_or_else(|| child_error("retirement child revision overflow"))?;
    Ok(doc! {
        "status": status,
        "record.status": status,
        "revision": revision,
        "record.revision": revision,
    })
}

pub(super) async fn preempt_resource(
    collection: &Collection<Document>,
    tx: &mut ClientSession,
    id: &str,
    lease: &Document,
    mutation: Document,
) -> Result<u64, ApplyError> {
    match preempt_with_fence(collection, tx, id, lease.clone(), mutation)
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
            GuardedWriteError::Invalid(error) => child_error(error),
        })? {
        PreemptionOutcome::Applied { fence } => Ok(fence),
        _ => Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    }
}

pub(super) fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[derive(Default)]
pub(super) struct HistoricalObligations {
    keys: BTreeSet<String>,
    pub(super) credential: Vec<CredentialTarget>,
    pub(super) unobserved_mint: bool,
    pub(super) original_mint: bool,
    homes: Vec<Document>,
}

impl HistoricalObligations {
    pub(super) fn covers_credential_key(
        &self,
        key: &str,
        generation: Option<u64>,
        generation_count: usize,
    ) -> bool {
        let targets: BTreeSet<_> = self
            .credential
            .iter()
            .filter(|target| {
                matches!(target, CredentialTarget::Key { provider_key_id, .. } if provider_key_id == key)
            })
            .collect();
        generation_count <= 1
            && ((generation.is_none() && targets.len() == 1)
                || (targets.is_empty() && self.keys.contains(key)))
    }

    pub(super) fn record(
        &mut self,
        row: &Document,
        kind: CompensationDebtKind,
        original_migrated_release: bool,
    ) -> Result<(), ApplyError> {
        let payload = row.get_document("payload").map_err(child_error)?;
        match kind {
            CompensationDebtKind::HomeStorageRelease => self.homes.push(payload.clone()),
            CompensationDebtKind::ChannelUnbind | CompensationDebtKind::PoolClaimCleanup => {}
            CompensationDebtKind::CredentialRevoke => {
                if row.contains_key("resource_kind") {
                    let targets: Vec<CredentialTarget> = mongodb::bson::deserialize_from_bson(
                        payload
                            .get("targets")
                            .ok_or_else(|| child_error("missing credential targets"))?
                            .clone(),
                    )
                    .map_err(child_error)?;
                    self.credential.extend(targets);
                    return Ok(());
                }
                let DebtPayload::MigratedCredential {
                    mint,
                    key_ids,
                    unobserved,
                } = decode_migrated_credential(row).map_err(child_error)?
                else {
                    return Err(child_error("expected migrated credential debt"));
                };
                if original_migrated_release {
                    self.keys.extend(key_ids);
                    self.unobserved_mint |= unobserved;
                    self.original_mint |= unobserved || mint.is_some();
                }
                self.credential.extend(mint);
            }
        }
        Ok(())
    }

    pub(super) fn unpaid_homes(
        &self,
        sandbox: &Sandbox,
        detached: Option<&SandboxHome>,
    ) -> Result<Vec<HomeReleaseTarget>, ApplyError> {
        let invalid = || child_error("original home obligations are not fully covered");
        let lifecycle = &sandbox.lifecycle;
        let provision = lifecycle.runtime_provision.as_ref();
        let operation_id = sandbox.in_flight_operation().map(|lease| &lease.op_id);
        let mut unpaid = Vec::new();
        let mut native = Vec::new();
        let mut covered_provision = false;
        for home in lifecycle
            .home
            .iter()
            .map(Box::as_ref)
            .chain(
                lifecycle
                    .superseded_homes
                    .iter()
                    .map(|entry| entry.home.as_ref()),
            )
            .chain(detached)
            .filter(|home| !home.released)
        {
            if detached.is_some_and(|fallback| {
                home.receipt.is_none()
                    && home.native_pool.is_none()
                    && home.request == fallback.request
            }) {
                continue;
            }
            home.validate(&sandbox.id).map_err(child_error)?;
            native.extend(original_native_runtime_id(home));
            let prior_home = self.covers("legacy_home", home);
            let targets = original_home_targets(home).map_err(child_error)?;
            if targets.is_empty() && !prior_home {
                return Err(invalid());
            }
            for target in targets {
                if let HomeReleaseTarget::Reservation(cleanup) = &target {
                    covered_provision |= provision.is_some_and(|reservation| {
                        reservation.generation == cleanup.request.runtime_generation
                            && operation_id == Some(&reservation.operation_id)
                    });
                }
                if !prior_home
                    && !self
                        .homes
                        .iter()
                        .any(|payload| retirement_home_payload_covers(payload, &target))
                    && !unpaid.contains(&target)
                {
                    unpaid.push(target);
                }
            }
        }
        for runtime in sandbox
            .runtime
            .iter()
            .chain(lifecycle.suspended_runtime.as_deref())
        {
            if !native.contains(&runtime.runtime_id) && !self.covers("legacy_runtime", runtime) {
                return Err(invalid());
            }
        }
        if let Some(reservation) = provision {
            if !covered_provision && !self.covers("legacy_runtime_provision", reservation) {
                return Err(invalid());
            }
        }
        Ok(unpaid)
    }

    fn covers<T: serde::de::DeserializeOwned + PartialEq>(
        &self,
        field: &str,
        expected: &T,
    ) -> bool {
        self.homes
            .iter()
            .filter_map(|payload| payload.get(field))
            .any(|value| {
                mongodb::bson::deserialize_from_bson::<T>(value.clone())
                    .is_ok_and(|observed| &observed == expected)
            })
    }
}
