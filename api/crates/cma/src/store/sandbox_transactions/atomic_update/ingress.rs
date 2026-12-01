use super::{conflict, corrupt, read_sandbox, rfc3339_from_millis, ApplyError};
use super::{ActiveImageUpdate, MongoSandboxStore, PausedImageUpdate};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::ReleasedRuntime;
use mongodb::bson::{doc, Bson};
use mongodb::ClientSession;

impl MongoSandboxStore {
    /// Qualify a repeat of the same in-flight target in the numbered store.
    pub(in crate::store) async fn matches_open_image_update(
        &self,
        sandbox: &Sandbox,
        target: &str,
    ) -> Result<bool, SandboxStoreError> {
        let Some(lease) = sandbox.in_flight_operation() else {
            return Ok(false);
        };
        let pin = match lease.op_kind {
            MajorOpKind::UpdateSandboxImage => doc! {
                "op_image_update_target.operation_id": &lease.op_id,
                "op_image_update_target.target_image": target,
            },
            MajorOpKind::ReviveSandbox if sandbox.pending_followup_update() == Some(target) => {
                doc! {
                    "op_image_update_intent.first_leg_id": &lease.op_id,
                    "op_image_update_intent.target_image": target,
                }
            }
            _ => return Ok(false),
        };
        let fence = super::signed(lease.op_fence, "in-flight image update fence")
            .map_err(SandboxStoreError::Corrupt)?;
        Ok(self
            .sandboxes
            .find_one(doc! { "$and": [pin, {
                "_id": sandbox.id.as_str(),
                "owner": sandbox.owner.as_str(),
                "status": sandbox.status.as_str(),
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_fence": fence,
            }] })
            .projection(doc! { "_id": 1 })
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .is_some())
    }

    /// Admit a qualified manual image on the captured Sandbox. The release
    /// fence, parent admission, and participant parking share a transaction.
    pub(crate) async fn admit_guarded_manual_runtime_update(
        &self,
        expected: &Sandbox,
        target: &str,
        release: &ReleasedRuntime,
    ) -> Result<Sandbox, SandboxStoreError> {
        let request_id = DeterministicKeyTree::ingress_scope_key(
            expected.owner.as_str(),
            "sandbox-manual-image-update",
            &format!("{}:{}:{target}", expected.id.as_str(), expected.revision),
        );
        let operation_id = match expected.status {
            SandboxStatus::Active => request_id.clone(),
            SandboxStatus::Paused => {
                DeterministicKeyTree::new(expected.id.as_str(), &request_id, 0)
                    .supervisor_operation_key("update.admit_original_image")
                    .to_string()
            }
            _ => return Err(SandboxStoreError::Conflict),
        };
        let accepted = doc! {
            "_id": expected.id.as_str(),
            "owner": expected.owner.as_str(),
            "$or": [
                { "op_image_update_target.request_id": &request_id, "op_image_update_target.target_image": target },
                { "op_image_update_intent.request_id": &request_id, "op_image_update_intent.target_image": target },
                { "op_image_update_result.request_id": &request_id, "op_image_update_result.target_image": target },
            ],
        };
        if let Some(row) = self
            .sandboxes
            .find_one(accepted.clone())
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?
        {
            return read_sandbox(&row);
        }
        let lane = expected
            .managed_runtime_lane()
            .filter(|lane| lane.version_in(release) == Some(target))
            .ok_or(SandboxStoreError::Conflict)?;
        let member = self
            .agent_manager_instance
            .as_deref()
            .filter(|member| !member.is_empty())
            .ok_or(SandboxStoreError::InvalidTransaction(
                "manual image update requires a manager incarnation",
            ))?;
        let now = self
            .sandbox_phases(expected.status.as_str())
            .server_time_ms()
            .await?;
        let at = rfc3339_from_millis(now).map_err(domain)?;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        let scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        match self
            .stage_manual_runtime_update(
                scope,
                expected,
                ActiveImageUpdate {
                    request_id: &request_id,
                    operation_id: &operation_id,
                    target_image: target,
                    owner_member: member,
                    owner_epoch: 0,
                    admitted_at_ms: now,
                    at: &at,
                    evidence: None,
                },
            )
            .await
        {
            Ok((session, next)) => {
                if let Err(error) = self.fence_released_admission(release, lane, session).await {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return Err(error);
                }
                let result = match commit_transaction(session).await {
                    CommitOutcome::Committed => next,
                    CommitOutcome::Unknown(error) => {
                        let row = self
                            .read_sandbox_operation_commit(session, accepted, error)
                            .await?;
                        read_sandbox(&row)?
                    }
                    CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                        return Err(unavailable(error));
                    }
                };
                self.sandbox_admitted.notify_one();
                Ok(result)
            }
            Err(error) => {
                session.abort_guarded().await.map_err(unavailable)?;
                Err(domain(error))
            }
        }
    }

    async fn stage_manual_runtime_update<'session>(
        &self,
        mut scope: TransactionScope<'session>,
        expected: &Sandbox,
        mut request: ActiveImageUpdate<'_>,
    ) -> Result<(&'session mut ClientSession, Sandbox), ApplyError> {
        let row = scope
            .find_one(
                &self.sandboxes,
                doc! { "_id": expected.id.as_str(), "owner": expected.owner.as_str() },
            )
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        request.owner_epoch = match row.get("owner_epoch") {
            Some(Bson::Int32(epoch)) => u64::try_from(*epoch).ok().filter(|epoch| *epoch > 0),
            Some(Bson::Int64(epoch)) => u64::try_from(*epoch).ok().filter(|epoch| *epoch > 0),
            None => Some(1),
            _ => None,
        }
        .ok_or_else(|| corrupt("invalid retained receiver epoch".into()))?;
        match expected.status {
            SandboxStatus::Active => {
                let (session, next, _, _) = self
                    .stage_active_image_update_with_agents(scope, expected, request)
                    .await?;
                Ok((session, next))
            }
            SandboxStatus::Paused => {
                let session = scope.release();
                let (next, _, _) = self
                    .stage_paused_image_update(
                        session,
                        expected,
                        PausedImageUpdate {
                            request_id: request.request_id,
                            first_leg_id: request.operation_id,
                            target_image: request.target_image,
                            owner_member: request.owner_member,
                            owner_epoch: request.owner_epoch,
                            admitted_at_ms: request.admitted_at_ms,
                            at: request.at,
                            evidence: None,
                        },
                    )
                    .await?;
                Ok((session, next))
            }
            _ => Err(conflict()),
        }
    }
}

fn domain(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => unavailable(error),
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
