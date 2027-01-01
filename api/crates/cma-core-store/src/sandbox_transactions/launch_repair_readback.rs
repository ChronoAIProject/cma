//! Same-session Launch repair qualification for Sandbox and Workspace storage.

use super::{
    launch_repair_receipt::{
        LAUNCH_ADDITIONAL_WORKSPACES, LAUNCH_WORKSPACE_LINEAGE, LAUNCH_WORKSPACE_PIN,
    },
    ApplyError,
};
use cma_operation_runner::fenced_timeout::{ProviderObjectVersion, QuiescenceTarget};
use futures_util::future::BoxFuture;
use layer2_core::{
    profiles::{WorkspaceProfileRef, WorkspaceProfileSnapshot},
    sandbox::{Sandbox, SandboxStoreError},
    DeterministicKeyTree, WorkspaceId,
};
use mongodb::{
    bson::{self, doc, Bson, Document},
    ClientSession, Collection,
};

pub mod provider_rules;
pub mod rules;
use provider_rules::{
    launch_authority, launch_claim_retained, launch_controller, launch_controller_identity,
    LaunchAuthority, LaunchClaimIdentity, LaunchController, LaunchPreviousTarget,
};
use rules::{
    launch_default_pin, launch_epoch, launch_key_source, launch_lineage, launch_profile_admitted,
    launch_reservation, launch_reservation_free, launch_reserved_ids, launch_reserved_indices,
    launch_workspace_action, launch_workspace_count_matches, launch_workspace_pin_matches,
    LaunchEpochError, LaunchEpochField, LaunchKeySource, LaunchPinSource, LaunchReservation,
    LaunchReservedIds, LaunchWorkspaceAction,
};

// formal: core — Decode BSON width and map the exact receiver-epoch rejection. | sandbox_transactions::launch_repair_readback::rules::launch_epoch
pub fn launch_repair_epoch(
    stored: Option<&Bson>,
    has_numbered_predecessor: bool,
) -> Result<i64, SandboxStoreError> {
    let field = match stored {
        None | Some(Bson::Null) => LaunchEpochField::Absent,
        Some(Bson::Int32(value)) => LaunchEpochField::Integer(i64::from(*value)),
        Some(Bson::Int64(value)) => LaunchEpochField::Integer(*value),
        _ => LaunchEpochField::Malformed,
    };
    launch_epoch(field, has_numbered_predecessor).map_err(|error| match error {
        LaunchEpochError::Invalid => {
            SandboxStoreError::Corrupt("invalid Sandbox receiver epoch".into())
        }
        LaunchEpochError::Exhausted => SandboxStoreError::Conflict,
    })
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

// formal: no decision — Construct the original Workspace qualification conflict.
fn workspace_conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

// formal: no decision — Preserve the original corruption detail.
fn workspace_corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

// formal: core — Pass the proved default or indexed action to the existing key library. | sandbox_transactions::launch_repair_readback::rules::launch_workspace_action
fn legacy_workspace_id(keys: &DeterministicKeyTree, index: u16) -> WorkspaceId {
    let key = match launch_workspace_action(index) {
        LaunchWorkspaceAction::Default => keys.supervisor_operation_key("default-workspace"),
        LaunchWorkspaceAction::Profile(index) => {
            keys.supervisor_operation_key(&format!("profile-workspace-{index}"))
        }
    };
    WorkspaceId(format!("wks_{key}"))
}

// formal: core — Compare the stored index and identifier with both original key derivations. | sandbox_transactions::launch_repair_readback::rules::launch_workspace_pin_matches
fn matches_workspace_pin(
    saved: (u16, &WorkspaceId),
    keys: &DeterministicKeyTree,
    index: u16,
) -> bool {
    launch_workspace_pin_matches(
        (saved.0, saved.1.as_str()),
        index,
        keys.bootstrap_workspace_id(index).as_str(),
        legacy_workspace_id(keys, index).as_str(),
    )
}

// formal: blocked — Read profiles and refuse an occupied row on the original session. | MongoDB ClientSession, async profile callback and BSON records | Decided by sandbox_transactions::launch_repair_readback::rules::launch_lineage, sandbox_transactions::launch_repair_readback::rules::launch_default_pin, sandbox_transactions::launch_repair_readback::rules::launch_profile_admitted, sandbox_transactions::launch_repair_readback::rules::launch_workspace_count_matches, sandbox_transactions::launch_repair_readback::rules::launch_key_source, sandbox_transactions::launch_repair_readback::rules::launch_reservation, sandbox_transactions::launch_repair_readback::rules::launch_reserved_ids, sandbox_transactions::launch_repair_readback::rules::launch_reserved_indices and sandbox_transactions::launch_repair_readback::rules::launch_reservation_free. | launch_repair_readback::a_launch_reserves_nothing_before_its_reads_are_answered
pub async fn qualify_launch_workspace<S: Sync>(
    profiles: &S,
    workspaces: &Collection<Document>,
    session: &mut ClientSession,
    row: &Document,
    current: &Sandbox,
    next: &Sandbox,
    fields: &mut Document,
    read_profile: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a WorkspaceProfileRef,
    ) -> BoxFuture<'a, Result<WorkspaceProfileSnapshot, ApplyError>>,
    valid_profile: fn(&WorkspaceProfileSnapshot, Option<&WorkspaceProfileRef>) -> bool,
) -> Result<(), ApplyError> {
    let predecessor = current.operation_lease();
    let successor = next.operation_lease().ok_or_else(workspace_conflict)?;
    // B2's initial cold admission owns the default ID throughout Launch repair.
    let lineage = WorkspaceAdmissionLineage {
        op_id: format!("create:{}", current.id),
        originating_fence: 1,
    };
    let retained_lineage = row
        .get(LAUNCH_WORKSPACE_LINEAGE)
        .map(|stored| bson::deserialize_from_bson::<WorkspaceAdmissionLineage>(stored.clone()))
        .transpose()
        .map_err(workspace_corrupt)?;
    let lineage_status = launch_lineage(
        (&lineage.op_id, lineage.originating_fence),
        retained_lineage
            .as_ref()
            .map(|stored| (stored.op_id.as_str(), stored.originating_fence)),
        predecessor.map(|lease| (lease.op_id.as_str(), lease.originating_fence())),
    );
    let references = &current.profile.content.workspace_profiles;
    let pin_source = launch_default_pin(
        lineage_status,
        row.get(LAUNCH_WORKSPACE_PIN),
        references.first(),
    );
    let original = DeterministicKeyTree::new(
        current.id.as_str(),
        &lineage.op_id,
        lineage.originating_fence,
    );
    let pin: LaunchWorkspacePin = match pin_source {
        LaunchPinSource::Stored(stored) => {
            bson::deserialize_from_bson(stored.clone()).map_err(workspace_corrupt)?
        }
        LaunchPinSource::Reconstruct(reference) => LaunchWorkspacePin {
            id: original.bootstrap_workspace_id(0),
            profile: read_profile(profiles, &mut *session, reference).await?,
        },
        LaunchPinSource::Refused => return Err(workspace_conflict()),
    };
    if !launch_profile_admitted(
        matches_workspace_pin((0, &pin.id), &original, 0),
        &pin.profile,
        references.first(),
        valid_profile,
    ) {
        return Err(workspace_conflict());
    }

    let prior: Option<Vec<AdditionalLaunchWorkspace>> = row
        .get(LAUNCH_ADDITIONAL_WORKSPACES)
        .map(|stored| bson::deserialize_from_bson(stored.clone()))
        .transpose()
        .map_err(workspace_corrupt)?;
    let later = references.iter().skip(1);
    if !launch_workspace_count_matches(prior.as_ref().map(Vec::len), later.len()) {
        return Err(workspace_conflict());
    }
    let prior_keys = match launch_key_source(predecessor) {
        LaunchKeySource::Predecessor(lease) => lease.effect_keys(current.id.as_str()),
        LaunchKeySource::Original => original.clone(),
    };
    let keys = successor.effect_keys(current.id.as_str());
    let mut reservations = Vec::with_capacity(later.len());
    for (offset, reference) in later.enumerate() {
        let index = u16::try_from(offset + 1).map_err(workspace_corrupt)?;
        let saved = prior.as_ref().and_then(|items| items.get(offset));
        let saved_pin_matches =
            saved.map(|saved| matches_workspace_pin((saved.index, &saved.id), &prior_keys, index));
        let (id, profile) = match (
            launch_reservation(saved_pin_matches, prior_keys == keys),
            saved,
        ) {
            (LaunchReservation::Retain, Some(saved)) => (saved.id.clone(), saved.profile.clone()),
            (LaunchReservation::Renumber, Some(saved)) => {
                (keys.bootstrap_workspace_id(index), saved.profile.clone())
            }
            (LaunchReservation::Reserve, None) => (
                keys.bootstrap_workspace_id(index),
                read_profile(profiles, &mut *session, reference).await?,
            ),
            _ => return Err(workspace_conflict()),
        };
        // The reservation above judged or derived the key.
        if !launch_profile_admitted(true, &profile, Some(reference), valid_profile) {
            return Err(workspace_conflict());
        }
        reservations.push(AdditionalLaunchWorkspace { index, id, profile });
    }

    // Phase C inserts these rows. An existing row at a reserved ID or profile
    // index would prevent that publication, regardless of the Launch's separate Workspace.
    let both = |keys: &DeterministicKeyTree, index: u16| {
        [
            keys.bootstrap_workspace_id(index),
            legacy_workspace_id(keys, index),
        ]
    };
    let default = both(&original, 0);
    let possible: Vec<_> = reservations
        .iter()
        .map(|item| (both(&prior_keys, item.index), both(&original, item.index)))
        .collect();
    let reserved: Vec<_> = reservations
        .iter()
        .zip(&possible)
        .map(|(item, (prior, original))| LaunchReservedIds {
            index: item.index,
            reserved: item.id.as_str(),
            prior: prior[0].as_str(),
            prior_historical: prior[1].as_str(),
            original: original[0].as_str(),
            original_historical: original[1].as_str(),
        })
        .collect();
    let reserved_ids = launch_reserved_ids(
        [pin.id.as_str(), default[0].as_str(), default[1].as_str()],
        &reserved,
    );
    let reserved_indices = launch_reserved_indices(&reserved);
    let occupied = workspaces
        .find_one(doc! { "$or": [
            { "_id": { "$in": reserved_ids } },
            { "sandbox_id": current.id.as_str(), "origin_type": "sandbox_profile",
              "origin_index": { "$in": reserved_indices } },
        ] })
        .projection(doc! { "_id": 1 })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if !launch_reservation_free(occupied) {
        return Err(workspace_conflict());
    }
    fields.extend(doc! {
        LAUNCH_WORKSPACE_PIN: bson::serialize_to_document(&pin).map_err(workspace_corrupt)?,
        LAUNCH_WORKSPACE_LINEAGE: bson::serialize_to_document(&lineage).map_err(workspace_corrupt)?,
        LAUNCH_ADDITIONAL_WORKSPACES: bson::serialize_to_bson(&reservations).map_err(workspace_corrupt)?,
    });
    Ok(())
}

// formal: core — Route the retained Home by its authority, then require launch_claim_retained for its native request and identity. Every refusal is the same conflict. A missing Home or attachment is a conflict. | sandbox_transactions::launch_repair_readback::provider_rules::launch_authority
pub fn launch_repair_target(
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
    let authority = attachment.receipt.native_authority.as_deref();
    let retained = authority.and_then(|_| home.retained_native_claim());
    let claim = match launch_authority(authority, home.native_pool.is_some(), retained) {
        LaunchAuthority::Unclaimed => None,
        LaunchAuthority::Claimed(authority, claim) => {
            let generation = sandbox
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.provision_generation);
            if !launch_claim_retained(
                (&claim.request, &authority.claim.request),
                |retained, recorded| retained == recorded,
                generation,
                claim.request.runtime_generation,
                &LaunchClaimIdentity {
                    name: &claim.name,
                    uid: &claim.uid,
                    sandbox: claim.sandbox_name.as_deref(),
                },
                &LaunchClaimIdentity {
                    name: &authority.claim.name,
                    uid: &authority.claim.uid,
                    sandbox: authority.claim.sandbox_name.as_deref(),
                },
                &claim.resource_version,
            ) {
                return Err(SandboxStoreError::Conflict);
            }
            Some(ProviderObjectVersion {
                uid: claim.uid.clone(),
                resource_version: claim.resource_version.clone(),
            })
        }
        LaunchAuthority::Refused => return Err(SandboxStoreError::Conflict),
    };
    let controller = launch_repair_controller(row, &allocation_id, claim.as_ref())?;
    Ok(QuiescenceTarget::Allocation {
        allocation_id,
        claim,
        controller,
    })
}

// formal: core — Decode the stored target once and route it with launch_controller_identity. | sandbox_transactions::launch_repair_readback::provider_rules::launch_controller
fn launch_repair_controller(
    row: &Document,
    allocation_id: &str,
    claim: Option<&ProviderObjectVersion>,
) -> Result<Option<ProviderObjectVersion>, SandboxStoreError> {
    let decoded = match row.get("op_quiescence_target") {
        None | Some(Bson::Null) => None,
        Some(stored) => Some(bson::deserialize_from_bson::<QuiescenceTarget>(
            stored.clone(),
        )),
    };
    let previous = match &decoded {
        None => LaunchPreviousTarget::Absent,
        Some(Err(_)) => LaunchPreviousTarget::Malformed,
        Some(Ok(QuiescenceTarget::Allocation {
            allocation_id: previous_id,
            claim: previous_claim,
            controller,
        })) => LaunchPreviousTarget::Allocation {
            same_custody: launch_controller_identity(
                allocation_id,
                previous_id,
                claim.map(ProviderObjectVersion::identity),
                previous_claim.as_ref().map(ProviderObjectVersion::identity),
                controller.as_ref().map(ProviderObjectVersion::identity),
            ),
        },
        Some(Ok(_)) => LaunchPreviousTarget::Foreign,
    };
    match (launch_controller(previous), decoded) {
        (LaunchController::Unset, _) => Ok(None),
        (LaunchController::Retained, Some(Ok(QuiescenceTarget::Allocation { controller, .. }))) => {
            Ok(controller)
        }
        (LaunchController::Corrupt, Some(Err(error))) => {
            Err(SandboxStoreError::Corrupt(error.to_string()))
        }
        _ => Err(SandboxStoreError::Conflict),
    }
}

#[cfg(test)]
mod tests;
