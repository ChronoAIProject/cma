use super::*;
use crate::sandbox::worker::fenced_timeout::{ProviderObjectVersion, QuiescenceTarget};
use layer2_core::profiles::{content_digest, WorkspaceProfileSnapshot};
use layer2_core::sandbox::{Sandbox, SandboxOrigin, WorkspaceOrigin};
use layer2_core::{DeterministicKeyTree, WorkspaceId};
use mongodb::bson::{self, Bson, Document};

const LAUNCH_WORKSPACE_PIN: &str = "op_create_workspace";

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

#[derive(serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct LaunchWorkspacePin {
    id: WorkspaceId,
    profile: WorkspaceProfileSnapshot,
}

pub(super) async fn qualify_launch_workspace(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    row: &Document,
    sandbox: &Sandbox,
    fields: &mut Document,
) -> Result<(), ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let SandboxOrigin::Trigger { launch_id } = &sandbox.origin else {
        return Err(conflict());
    };
    let pinned: Option<LaunchWorkspacePin> = row
        .get(LAUNCH_WORKSPACE_PIN)
        .map(|value| bson::deserialize_from_bson(value.clone()))
        .transpose()
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let retained = store
        .workspaces
        .find_one(doc! {
            "sandbox_id": sandbox.id.as_str(),
            "origin_type": "trigger",
            "origin_launch_id": launch_id,
        })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(read_workspace)
        .transpose()
        .map_err(ApplyError::Domain)?;
    let retained = retained
        .map(|workspace| {
            if workspace.owner != sandbox.owner
                || workspace.sandbox_id != sandbox.id
                || workspace.removed_at.is_some()
                || !matches!(&workspace.origin, WorkspaceOrigin::Trigger { launch_id: id } if id == launch_id)
            {
                return Err(conflict());
            }
            Ok(LaunchWorkspacePin { id: workspace.id, profile: workspace.profile })
        })
        .transpose()?;
    let pin = match (pinned, retained) {
        (Some(pin), Some(retained)) if pin != retained => return Err(conflict()),
        (Some(pin), _) | (None, Some(pin)) => pin,
        (None, None) => return Err(conflict()),
    };
    if !pin
        .id
        .as_str()
        .strip_prefix("wks_")
        .is_some_and(|id| !id.is_empty())
        || pin.profile.id.as_str().is_empty()
        || pin.profile.revision == 0
        || pin.profile.content.validate().is_err()
        || content_digest(&pin.profile.content).ok().as_ref() != Some(&pin.profile.digest)
    {
        return Err(conflict());
    }
    fields.insert(
        LAUNCH_WORKSPACE_PIN,
        bson::serialize_to_document(&pin)
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?,
    );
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
    let claim = match (
        home.native_pool.as_deref(),
        attachment.receipt.native_authority.as_deref(),
    ) {
        (None, None) => None,
        (Some(pool), Some(authority)) if !pool.cleaned && pool.cleanup.is_none() => {
            let claim = pool.claim.as_ref().ok_or(SandboxStoreError::Conflict)?;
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
            _ => return Err(SandboxStoreError::Conflict),
        },
    }
}

#[cfg(test)]
mod launch_repair_tests {
    use super::*;
    use crate::store::sandbox_mongo_integration_tests::{
        native_home_fixture::native_home, sandbox,
    };
    use layer2_core::sandbox::RuntimeBinding;

    #[test]
    fn launch_repair_reserves_epoch_one_only_without_a_numbered_predecessor() {
        for missing in [None, Some(&Bson::Null)] {
            assert_eq!(launch_repair_epoch(missing, false).unwrap(), 1);
            assert!(launch_repair_epoch(missing, true).is_err());
        }
        assert_eq!(launch_repair_epoch(Some(&Bson::Int32(7)), true).unwrap(), 8);
        assert_eq!(launch_repair_epoch(Some(&Bson::Int64(7)), true).unwrap(), 8);
        assert!(launch_repair_epoch(Some(&Bson::Int64(i64::MAX)), true).is_err());
        assert!(launch_repair_epoch(Some(&Bson::Int64(0)), true).is_err());
    }

    #[test]
    fn launch_repair_rejects_an_incomplete_or_foreign_controller() {
        let allocation_id = "sbx-fixture";
        let expected = ProviderObjectVersion {
            uid: "controller".into(),
            resource_version: "9".into(),
        };
        let row = |id: &str, controller: &ProviderObjectVersion| {
            doc! { "op_quiescence_target": {
                "kind": "allocation", "allocation_id": id, "claim": Bson::Null,
                "controller": bson::serialize_to_document(controller).unwrap(),
            } }
        };
        assert_eq!(
            launch_repair_controller(&row(allocation_id, &expected), allocation_id, None).unwrap(),
            Some(expected.clone())
        );
        assert_eq!(
            launch_repair_controller(&doc! {}, allocation_id, None).unwrap(),
            None
        );
        assert!(launch_repair_controller(&row("foreign", &expected), allocation_id, None).is_err());
        for incomplete in [
            ProviderObjectVersion {
                uid: String::new(),
                ..expected.clone()
            },
            ProviderObjectVersion {
                resource_version: String::new(),
                ..expected.clone()
            },
        ] {
            assert!(launch_repair_controller(
                &row(allocation_id, &incomplete),
                allocation_id,
                None
            )
            .is_err());
        }
    }

    #[test]
    fn launch_repair_requires_the_native_claim_receipt_and_generation_to_agree() {
        let mut model = sandbox("sbx_fixture_repair");
        model.runtime = Some(RuntimeBinding {
            runtime_id: "runtime".into(),
            runtime_version: "image".into(),
            bound_at: "2026-09-05T00:00:00Z".into(),
            provision_generation: Some(1),
            boot_id: Some("a".repeat(32)),
        });
        model.lifecycle.home = Some(Box::new(native_home(&model.id)));
        assert!(matches!(launch_repair_target(&doc! {}, &model).unwrap(),
            QuiescenceTarget::Allocation { claim: Some(ref claim), .. } if claim.uid == "claim-uid"));
        let mut wrong_generation = model.clone();
        wrong_generation
            .runtime
            .as_mut()
            .unwrap()
            .provision_generation = Some(2);
        assert!(launch_repair_target(&doc! {}, &wrong_generation).is_err());
        let mut wrong_claim = model;
        let home = wrong_claim.lifecycle.home.as_mut().unwrap();
        home.native_pool
            .as_mut()
            .unwrap()
            .claim
            .as_mut()
            .unwrap()
            .uid = "foreign".into();
        assert!(launch_repair_target(&doc! {}, &wrong_claim).is_err());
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
            Receipt::SaveSandbox(event, revival, origin_recorded),
        ) => {
            let stored = store
                .sandboxes
                .find_one(doc! { "_id": sandbox.id.as_str() })
                .read_concern(ReadConcern::snapshot())
                .session(&mut session)
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
                .as_ref()
                .map(read_sandbox)
                .transpose()?;
            let mut expected = std::borrow::Cow::Borrowed(sandbox.as_ref());
            if *origin_recorded {
                expected.to_mut().lifecycle.runtime_image_origin =
                    Some(layer2_core::sandbox::SandboxRuntimeImageOrigin::ManagedMachine);
            }
            Ok(
                command_revival::matches(store, &mut session, revival.as_ref()).await?
                    && crate::store::work_lease_update::sandbox_matches(stored.as_ref(), &expected)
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
