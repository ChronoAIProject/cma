use super::*;
use crate::sandbox::native_retire::{
    original_home_targets, original_native_runtime_id, retirement_home_payload_covers,
};
use crate::store::outbox_debts::{CredentialTarget, HomeReleaseTarget, Origin};
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{preempt_with_fence, GuardedWriteError, PreemptionOutcome};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{SandboxEventKind, WorkspaceStatus, WorkspaceWorkState};
use layer2_core::{CompensationDebtKind, WorkspaceId};
use mongodb::{bson::Bson, Collection};
use std::collections::BTreeSet;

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

pub(super) async fn close_hierarchy(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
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
    super::capture::close_agents(store, tx, origin, at, &lease).await?;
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
                workspace.work = WorkspaceWorkState {
                    authority_protocol: workspace.work.authority_protocol,
                    prepare_recovery: workspace.work.prepare_recovery,
                    prepare_observations: workspace.work.prepare_observations,
                    execution: workspace.work.execution,
                    next_fence: workspace.work.next_fence,
                    ..WorkspaceWorkState::settled(at.into())
                };
                crate::store::workspaces::workspace_replacement_fields(&workspace)
                    .map_err(ApplyError::Domain)?
            } else {
                update
            };
            preempt_resource(collection, tx, id, &lease, doc! { "$set": fields }).await?;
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

impl MongoSandboxStore {
    pub(in crate::store) async fn retirement_transaction<T>(
        &self,
        apply: impl AsyncFn(&mut ClientSession) -> Result<T, ApplyError>,
        confirm: impl AsyncFn(T) -> Result<Option<T>, SandboxStoreError>,
    ) -> Result<T, SandboxStoreError> {
        let mut tx = self.client.start_session().await.map_err(unavailable)?;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            start_transaction(&mut tx).await.map_err(unavailable)?;
            let result = match apply(&mut tx).await {
                Ok(result) => result,
                Err(error) => {
                    let aborted = tx.abort_guarded().await;
                    match error {
                        ApplyError::Driver(error)
                            if retryable_body_error(&error)
                                && attempt + 1 < TRANSACTION_ATTEMPTS =>
                        {
                            aborted.map_err(unavailable)?;
                            continue;
                        }
                        ApplyError::Driver(error) => {
                            let original = error
                                .get_custom::<super::OutboxIdentityCollision>()
                                .map_or(&error, |collision| &collision.0);
                            return Err(unavailable(original));
                        }
                        ApplyError::Domain(error) => return Err(error),
                    }
                }
            };
            match commit_transaction(&mut tx).await {
                CommitOutcome::Committed => return Ok(result),
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Unknown(error) => {
                    return confirm(result).await?.ok_or_else(|| unavailable(error));
                }
                CommitOutcome::Failed(error) => return Err(unavailable(error)),
            }
        }
        Err(SandboxStoreError::Unavailable(
            "retirement commit could not be confirmed".into(),
        ))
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
            CompensationDebtKind::ChannelUnbind => {}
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
                if let Some(keys) = payload
                    .get("legacy_provider_key_ids")
                    .filter(|_| original_migrated_release)
                {
                    let keys: Vec<String> =
                        mongodb::bson::deserialize_from_bson(keys.clone()).map_err(child_error)?;
                    self.keys.extend(keys);
                }
                self.unobserved_mint |= original_migrated_release
                    && payload.get_bool("legacy_unobserved").ok() == Some(true);
                self.original_mint |= self.unobserved_mint;
                if let Ok(mint_op_id) = payload.get_str("mint_op_id") {
                    self.credential.push(CredentialTarget::Mint {
                        mint_op_id: mint_op_id.into(),
                        provider_identity: payload
                            .get_str("provider_identity")
                            .map_err(child_error)?
                            .into(),
                        request_digest: payload
                            .get_str("request_digest")
                            .map_err(child_error)?
                            .into(),
                    });
                    self.original_mint |= original_migrated_release;
                }
            }
        }
        Ok(())
    }

    pub(super) fn unpaid_homes(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Vec<HomeReleaseTarget>, ApplyError> {
        let invalid = || child_error("original home obligations are not fully covered");
        let lifecycle = &sandbox.lifecycle;
        let provision = lifecycle.runtime_provision.as_ref();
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
            .filter(|home| !home.released)
        {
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
                            && sandbox
                                .operation_lease()
                                .is_some_and(|lease| lease.op_id == reservation.operation_id)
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
