use super::*;
use crate::sandbox::worker::fenced_timeout::{ProviderObjectVersion, QuiescenceTarget};
use crate::store::sandboxes::{read_admitted_workspace_profile, valid_admitted_workspace_profile};
use layer2_core::profiles::WorkspaceProfileSnapshot;
use layer2_core::sandbox::Sandbox;
use layer2_core::{DeterministicKeyTree, WorkspaceId};
use mongodb::bson::{self, Bson, Document};

pub(super) use cma_core_store::sandbox_transactions::launch_repair_receipt::{
    LAUNCH_ADDITIONAL_WORKSPACES, LAUNCH_WORKSPACE_LINEAGE, LAUNCH_WORKSPACE_PIN,
};

pub(super) fn launch_repair_epoch(
    stored: Option<&Bson>,
    has_numbered_predecessor: bool,
) -> Result<i64, SandboxStoreError> {
    let previous = match stored {
        None | Some(Bson::Null) if !has_numbered_predecessor => 0,
        Some(Bson::Int32(value)) if *value > 0 => i64::from(*value),
        Some(Bson::Int64(value)) if *value > 0 => *value,
        _ => {
            return Err(SandboxStoreError::Corrupt(
                "invalid Sandbox receiver epoch".into(),
            ))
        }
    };
    previous.checked_add(1).ok_or(SandboxStoreError::Conflict)
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct LaunchWorkspacePin {
    id: WorkspaceId,
    profile: WorkspaceProfileSnapshot,
}

#[derive(serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct WorkspaceAdmissionLineage {
    op_id: String,
    originating_fence: u64,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct AdditionalLaunchWorkspace {
    index: u16,
    id: WorkspaceId,
    profile: WorkspaceProfileSnapshot,
}

fn workspace_conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

fn workspace_corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

fn legacy_workspace_id(keys: &DeterministicKeyTree, index: u16) -> WorkspaceId {
    let key = match index {
        0 => keys.supervisor_operation_key("default-workspace"),
        index => keys.supervisor_operation_key(&format!("profile-workspace-{index}")),
    };
    WorkspaceId(format!("wks_{key}"))
}

fn matches_workspace_pin(saved: &WorkspaceId, keys: &DeterministicKeyTree, index: u16) -> bool {
    saved == &keys.bootstrap_workspace_id(index) || saved == &legacy_workspace_id(keys, index)
}

pub(super) async fn qualify_launch_workspace(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    row: &Document,
    current: &Sandbox,
    next: &Sandbox,
    fields: &mut Document,
) -> Result<(), ApplyError> {
    let predecessor = current.operation_lease();
    let successor = next.operation_lease().ok_or_else(workspace_conflict)?;
    // B2's initial cold admission owns the default ID throughout Launch repair.
    let lineage = WorkspaceAdmissionLineage {
        op_id: format!("create:{}", current.id),
        originating_fence: 1,
    };
    let retained_lineage = row.get(LAUNCH_WORKSPACE_LINEAGE);
    if let Some(stored) = retained_lineage {
        let stored: WorkspaceAdmissionLineage =
            bson::deserialize_from_bson(stored.clone()).map_err(workspace_corrupt)?;
        if predecessor.is_none() || stored != lineage {
            return Err(workspace_conflict());
        }
    }
    let can_reconstruct = predecessor.is_some_and(|lease| {
        retained_lineage.is_some()
            || (lease.op_id == lineage.op_id
                && lease.originating_fence() == lineage.originating_fence)
    });
    let original = DeterministicKeyTree::new(
        current.id.as_str(),
        &lineage.op_id,
        lineage.originating_fence,
    );
    let references = &current.profile.content.workspace_profiles;
    let pin: LaunchWorkspacePin = match row.get(LAUNCH_WORKSPACE_PIN) {
        Some(stored) => bson::deserialize_from_bson(stored.clone()).map_err(workspace_corrupt)?,
        None if can_reconstruct => LaunchWorkspacePin {
            id: original.bootstrap_workspace_id(0),
            profile: read_admitted_workspace_profile(
                store,
                &mut *session,
                references.first().ok_or_else(workspace_conflict)?,
            )
            .await?,
        },
        None => return Err(workspace_conflict()),
    };
    if !matches_workspace_pin(&pin.id, &original, 0)
        || !valid_admitted_workspace_profile(&pin.profile, references.first())
    {
        return Err(workspace_conflict());
    }

    let prior: Option<Vec<AdditionalLaunchWorkspace>> = row
        .get(LAUNCH_ADDITIONAL_WORKSPACES)
        .map(|stored| bson::deserialize_from_bson(stored.clone()))
        .transpose()
        .map_err(workspace_corrupt)?;
    let later = references.iter().skip(1);
    if prior
        .as_ref()
        .is_some_and(|items| items.len() != later.len())
    {
        return Err(workspace_conflict());
    }
    let prior_keys = predecessor
        .map(|lease| lease.effect_keys(current.id.as_str()))
        .unwrap_or_else(|| original.clone());
    let keys = successor.effect_keys(current.id.as_str());
    let mut reservations = Vec::with_capacity(later.len());
    for (offset, reference) in later.enumerate() {
        let index = u16::try_from(offset + 1).map_err(workspace_corrupt)?;
        let mut id = keys.bootstrap_workspace_id(index);
        let profile = if let Some(saved) = prior.as_ref().and_then(|items| items.get(offset)) {
            if saved.index != index || !matches_workspace_pin(&saved.id, &prior_keys, index) {
                return Err(workspace_conflict());
            }
            if prior_keys == keys {
                id = saved.id.clone();
            }
            saved.profile.clone()
        } else {
            read_admitted_workspace_profile(store, &mut *session, reference).await?
        };
        if !valid_admitted_workspace_profile(&profile, Some(reference)) {
            return Err(workspace_conflict());
        }
        reservations.push(AdditionalLaunchWorkspace { index, id, profile });
    }

    // Phase C inserts these rows. An existing row at a reserved ID or profile
    // index would prevent that publication, regardless of the Launch's separate Workspace.
    let mut reserved_ids = vec![
        pin.id.0.clone(),
        original.bootstrap_workspace_id(0).0,
        legacy_workspace_id(&original, 0).0,
    ];
    for item in &reservations {
        reserved_ids.push(item.id.0.clone());
        for prior in [&prior_keys, &original] {
            reserved_ids.push(prior.bootstrap_workspace_id(item.index).0);
            reserved_ids.push(legacy_workspace_id(prior, item.index).0);
        }
    }
    let reserved_indices = reservations
        .iter()
        .map(|item| i32::from(item.index))
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    if store
        .workspaces
        .find_one(doc! { "$or": [
            { "_id": { "$in": reserved_ids } },
            { "sandbox_id": current.id.as_str(), "origin_type": "sandbox_profile",
              "origin_index": { "$in": reserved_indices } },
        ] })
        .projection(doc! { "_id": 1 })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .is_some()
    {
        return Err(workspace_conflict());
    }
    fields.extend(doc! {
        LAUNCH_WORKSPACE_PIN: bson::serialize_to_document(&pin).map_err(workspace_corrupt)?,
        LAUNCH_WORKSPACE_LINEAGE: bson::serialize_to_document(&lineage).map_err(workspace_corrupt)?,
        LAUNCH_ADDITIONAL_WORKSPACES: bson::serialize_to_bson(&reservations).map_err(workspace_corrupt)?,
    });
    Ok(())
}

pub(super) fn launch_repair_target(
    row: &Document,
    sandbox: &Sandbox,
) -> Result<QuiescenceTarget, SandboxStoreError> {
    let allocation_id = DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str());
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let attachment = home.attachment().ok_or(SandboxStoreError::Conflict)?;
    let claim = match attachment.receipt.native_authority.as_deref() {
        None if home.native_pool.is_none() => None,
        Some(authority) => {
            let claim = home
                .retained_native_claim()
                .ok_or(SandboxStoreError::Conflict)?;
            let generation = sandbox
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.provision_generation);
            if Some(claim.request.runtime_generation) != generation
                || claim.request != authority.claim.request
                || claim.name != authority.claim.name
                || claim.uid != authority.claim.uid
                || claim.sandbox_name != authority.claim.sandbox_name
            {
                return Err(SandboxStoreError::Conflict);
            }
            let version = ProviderObjectVersion {
                uid: claim.uid.clone(),
                resource_version: claim.resource_version.clone(),
            };
            if !version_present(&version) {
                return Err(SandboxStoreError::Conflict);
            }
            Some(version)
        }
        _ => return Err(SandboxStoreError::Conflict),
    };
    let controller = launch_repair_controller(row, &allocation_id, claim.as_ref())?;
    Ok(QuiescenceTarget::Allocation {
        allocation_id,
        claim,
        controller,
    })
}

fn version_present(version: &ProviderObjectVersion) -> bool {
    !version.uid.trim().is_empty() && !version.resource_version.trim().is_empty()
}

fn launch_repair_controller(
    row: &Document,
    allocation_id: &str,
    claim: Option<&ProviderObjectVersion>,
) -> Result<Option<ProviderObjectVersion>, SandboxStoreError> {
    match row.get("op_quiescence_target") {
        None | Some(Bson::Null) => Ok(None),
        Some(stored) => match bson::deserialize_from_bson(stored.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
        {
            QuiescenceTarget::Allocation {
                allocation_id: previous_id,
                claim: previous_claim,
                controller,
            } if previous_id == allocation_id
                && previous_claim
                    .as_ref()
                    .is_none_or(|saved| Some(saved) == claim)
                && controller.as_ref().is_none_or(version_present) =>
            {
                Ok(controller)
            }
            _ => Err(SandboxStoreError::Conflict),
        },
    }
}

pub(super) async fn reconcile(
    store: &MongoSandboxStore,
    transaction: &SandboxTransaction,
    receipt: &Receipt,
    snapshot_time: Timestamp,
    retirement_wake: &mut Option<RetirementReceipt>,
) -> Result<bool, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(snapshot_time)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    match (transaction, receipt) {
        (
            SandboxTransaction::CreateWorktreeAndAgent {
                worktree, agent, ..
            },
            Receipt::Create(event),
        ) => {
            let stored_worktree = store
                .worktrees
                .find_one(doc! { "_id": worktree.id.as_str() })
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                .as_ref()
                .map(read_worktree)
                .transpose()?;
            let stored_agent = store
                .agents
                .find_one(doc! { "_id": agent.id.as_str() })
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                .as_ref()
                .map(read_agent)
                .transpose()?;
            Ok(stored_worktree.as_ref() == Some(worktree.as_ref())
                && stored_agent.as_ref() == Some(agent.as_ref())
                && reconcile_event_with_snapshot_session(store, event, &mut session)
                    .await?
                    .is_some())
        }
        (
            SandboxTransaction::SaveSandboxAndAppend { sandbox, .. },
            Receipt::SaveSandbox(event, revival, repair),
        ) => {
            let row = store
                .sandboxes
                .find_one(doc! { "_id": sandbox.id.as_str() })
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            if let Some(repair) = repair {
                if !repair
                    .matches(
                        &mut session,
                        row.as_ref(),
                        &sandbox.credential.source,
                        |session, guard| super::launch_guard_read(store, session, guard),
                    )
                    .await?
                {
                    return Ok(false);
                }
            }
            let stored = row.as_ref().map(read_sandbox).transpose()?;
            Ok(
                command_revival::matches(store, &mut session, revival.as_ref()).await?
                    && crate::store::work_lease_update::sandbox_matches(stored.as_ref(), sandbox)
                    && reconcile_event_with_snapshot_session(store, event, &mut session)
                        .await?
                        .is_some(),
            )
        }
        (
            SandboxTransaction::SaveWorkspaceAndAppend { workspace, .. },
            Receipt::SaveWorkspace(event, retirement),
        ) => {
            let stored = store
                .workspaces
                .find_one(doc! { "_id": workspace.id.as_str() })
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                .as_ref()
                .map(read_workspace)
                .transpose()?;
            if !crate::store::work_lease_update::workspace_matches(stored.as_ref(), workspace)
                || reconcile_event_with_snapshot_session(store, event, &mut session)
                    .await?
                    .is_none()
            {
                return Ok(false);
            }
            let Some(retirement) = retirement else {
                return Ok(true);
            };
            let receipt = retirement.receipt();
            let filter = doc! {
                "_id": receipt.sandbox_id.as_str(),
                "owner": receipt.owner.as_str(),
                "status": { "$in": ["retiring", "retired"] },
                "owner_slot_released": true,
                "retirement_seal.receipt": mongodb::bson::serialize_to_document(receipt)
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
            };
            let row = store
                .sandboxes
                .find_one(filter)
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            let Some(row) = row else {
                return Ok(false);
            };
            if matches!(
                repository_failure::qualify_retirement_snapshot(&row, retirement.clone())?,
                RetirementOutcome::Retired { .. }
            ) {
                *retirement_wake = None;
            }
            Ok(true)
        }
        _ => Err(SandboxStoreError::Corrupt(
            "transaction receipt kind does not match its command".into(),
        )),
    }
}

#[cfg(test)]
#[path = "readback/launch_repair_tests.rs"]
mod launch_repair_tests;
