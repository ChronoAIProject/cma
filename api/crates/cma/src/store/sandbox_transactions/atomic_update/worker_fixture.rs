use super::{
    ActiveImageUpdate, ImageUpdateBatchDispatch, ImageUpdatePublication, ImageUpdateReopenChanges,
};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::{CredentialMaterial, SandboxCredentialCustody};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use layer2_core::sandbox::agent_io::AdmittedAgentCommand;
use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStore, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind, Sandbox};
use layer2_core::AgentId;
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
use mongodb::bson::doc;
use std::collections::BTreeMap;

type FixtureChanges = (
    Sandbox,
    Vec<SandboxLifecycleAgentMutation>,
    BTreeMap<AgentId, HostedAttachmentIdentity>,
    Vec<RetainedDirectoryTombstone>,
);

impl MongoSandboxStore {
    pub(crate) async fn seed_worker_image_update_fixture(
        &self,
        image: &str,
        managed_desktop: bool,
        holder: &str,
    ) -> (Sandbox, OperationContext) {
        let mut sandbox = Self::retained_pause_fixture_sandbox();
        self.create_sandbox(sandbox.clone()).await.unwrap();
        if managed_desktop {
            use layer2_core::sandbox::{SandboxOrigin, SandboxRuntimeImageOrigin};
            sandbox.origin = SandboxOrigin::Lifecycle {
                operation_id: "fixture-desktop".into(),
            };
            sandbox.profile.content.runtime_image =
                Some(sandbox.runtime.as_ref().unwrap().runtime_version.clone());
            sandbox.profile.digest =
                layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
            sandbox.lifecycle.runtime_image_origin =
                Some(SandboxRuntimeImageOrigin::ManagedDesktop);
            sandbox.validate().unwrap();
        }
        let mut fields = super::sandbox_replacement_fields(&sandbox).unwrap();
        fields.insert("owner_epoch", 1_i64);
        let updated = self
            .sandboxes
            .update_one(doc! {"_id": sandbox.id.as_str()}, doc! {"$set": fields})
            .await
            .unwrap();
        assert_eq!(updated.matched_count, 1);
        let at_ms = self
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap();
        let at =
            super::rfc3339_from_millis(at_ms).unwrap_or_else(|_| panic!("invalid fixture time"));
        let mut session = self.client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let (_, lease, _) = self
            .stage_active_image_update(
                &mut session,
                &sandbox,
                ActiveImageUpdate {
                    request_id: "fixture-update-parent",
                    operation_id: "fixture-update-target",
                    target_image: image,
                    owner_member: holder,
                    owner_epoch: 1,
                    admitted_at_ms: at_ms,
                    at: &at,
                    evidence: None,
                },
            )
            .await
            .unwrap_or_else(|error| match error {
                super::ApplyError::Domain(error) => panic!("{error}"),
                super::ApplyError::Driver(error) => panic!("{error}"),
            });
        assert!(matches!(
            commit_transaction(&mut session).await,
            CommitOutcome::Committed
        ));
        let ctx = self
            .read_admitted_sandbox_operation(
                &sandbox.id,
                layer2_core::sandbox_shard_id(sandbox.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ctx.lease, lease);
        (sandbox, ctx)
    }

    pub(crate) async fn seed_image_update_custody(
        &self,
        sandbox: &Sandbox,
        custody: &MongoSandboxCredentialStore,
    ) -> CredentialMaterial {
        let material = CredentialMaterial {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            source: sandbox.credential.source.clone(),
            authority: sandbox.credential.current.clone().unwrap(),
            value: crate::auth::persistence::SecretValue::new("fixture-material".into()),
            github_route: None,
        };
        custody.insert(material.clone()).await.unwrap();
        material
    }

    pub(crate) async fn seed_image_update_command(
        &self,
        sandbox: &Sandbox,
        agent: &Agent,
    ) -> AdmittedAgentCommand {
        use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::work_tests::live_request;
        let command = live_request(agent, sandbox, "fixture-original-command")
            .record(1, agent.conversation.last_seq, None)
            .unwrap();
        self.agent_commands
            .insert_one(crate::store::agent_commands::records::document(&command).unwrap())
            .await
            .unwrap();
        command
    }

    pub(crate) async fn advance_image_update_fixture_cursor(&self, previous: &Agent) -> Agent {
        let mut next = previous.clone();
        next.conversation.last_seq += 1;
        let log = AgentLogEntry {
            agent_id: next.id.clone(),
            seq: next.conversation.last_seq,
            appended_at: layer2_core::now_rfc3339(),
            kind: AgentLogKind::ConversationOpened {
                conversation_id: next.conversation.conversation_id.clone().unwrap(),
                runtime_generation: next.conversation.runtime_generation.unwrap(),
            },
        };
        self.agent_log
            .insert_one(crate::store::agent_log::log_document(&log).unwrap())
            .await
            .unwrap();
        let record = crate::store::agents::agent_document(&next).unwrap();
        let changed = self
            .agents
            .update_one(
                doc! { "_id": next.id.as_str() },
                doc! { "$set": {
                    "record": record.get_document("record").unwrap(),
                    "last_seq": record.get("last_seq").unwrap(),
                } },
            )
            .await
            .unwrap();
        assert_eq!(changed.matched_count, 1);
        next
    }

    pub(crate) async fn record_image_update_fixture_dispatch(
        &self,
        ctx: &OperationContext,
        runtime_id: String,
        receiver: RuntimeIdentity,
        payload_sha256: String,
        tombstones: Vec<RetainedDirectoryTombstone>,
    ) -> ImageUpdateBatchDispatch {
        let dispatch = ImageUpdateBatchDispatch {
            runtime_id,
            receiver,
            payload_sha256,
            tombstones,
        };
        let confirmed = self
            .confirm_image_update_batch_dispatch(ctx, &dispatch)
            .await
            .unwrap();
        assert!(matches!(
            confirmed,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ));
        dispatch
    }

    pub(crate) async fn publish_image_update_fixture_reopen(
        &self,
        ctx: &OperationContext,
        dispatch: &ImageUpdateBatchDispatch,
        receipt_sha256: &str,
        custody: &MongoSandboxCredentialStore,
        material: &CredentialMaterial,
        verify: impl FnOnce(
            Sandbox,
            Vec<Agent>,
            BTreeMap<AgentId, uuid::Uuid>,
        ) -> Result<FixtureChanges, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.publish_image_update_reopen(
            ctx,
            ImageUpdatePublication {
                dispatch,
                receipt_sha256,
                custody,
                credential: &material.authority,
                rollback: None,
            },
            |snapshot| {
                let (next, agents, attachments, tombstones) =
                    verify(snapshot.sandbox, snapshot.agents, snapshot.output_streams)?;
                Ok(ImageUpdateReopenChanges {
                    next,
                    agents,
                    attachments,
                    tombstones,
                })
            },
        )
        .await
    }
}
