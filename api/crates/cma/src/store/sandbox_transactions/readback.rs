use super::*;
use crate::sandbox::worker::fenced_timeout::{ProviderObjectVersion, QuiescenceTarget};
use layer2_core::sandbox::Sandbox;
use layer2_core::DeterministicKeyTree;
use mongodb::bson::{self, Bson, Document};

pub(super) fn launch_repair_target(
    row: &Document,
    sandbox: &Sandbox,
) -> Result<QuiescenceTarget, SandboxStoreError> {
    let allocation_id = DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str());
    let claim = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.native_pool.as_ref())
        .and_then(|pool| pool.claim.as_ref())
        .map(|claim| ProviderObjectVersion {
            uid: claim.uid.clone(),
            resource_version: claim.resource_version.clone(),
        });
    let controller = match row.get("op_quiescence_target") {
        None | Some(Bson::Null) => None,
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
                    .is_none_or(|saved| Some(saved) == claim.as_ref()) =>
            {
                controller
            }
            _ => return Err(SandboxStoreError::Conflict),
        },
    };
    Ok(QuiescenceTarget::Allocation {
        allocation_id,
        claim,
        controller,
    })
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
