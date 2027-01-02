use super::ActiveImageUpdate;
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::{CredentialMaterial, SandboxCredentialCustody};
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use layer2_core::sandbox::agent_io::AdmittedAgentCommand;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxStore};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind, Sandbox, SandboxStatus};
use mongodb::bson::doc;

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
        if managed_desktop {
            let mut initial = sandbox.clone();
            initial.status = SandboxStatus::Provisioning;
            initial.revision = 1;
            let name = SandboxAdmissionName::Exact(initial.name.clone());
            let admission =
                SandboxAdmission::new(initial, name.clone(), 1, sandbox.created_at.clone())
                    .unwrap();
            fields.insert(
                "admission_name",
                mongodb::bson::serialize_to_bson(&name).unwrap(),
            );
            fields.insert("admission_fingerprint", admission.admission_fingerprint);
        }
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
                },
                None,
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
        custody.seed_retained_for_test(&material).await;
        let stored = custody
            .get(&sandbox.id, material.authority.generation)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.source, material.source);
        assert_eq!(stored.authority, material.authority);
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

    pub(crate) async fn admit_updated_sandbox_pause_fixture(
        &self,
        current: &Sandbox,
    ) -> OperationContext {
        use crate::store::agent_log_segments::transaction_scope::TransactionScope;
        use crate::store::sandbox_controls::atomic_pause_revive::{
            retained_command_epoch, RetainedPause, RetainedPauseCause,
        };
        let now = self
            .sandbox_phases(current.status.as_str())
            .server_time_ms()
            .await
            .unwrap();
        let at = super::rfc3339_from_millis(now).unwrap_or_else(|_| panic!("invalid fixture time"));
        let mut session = self.client.start_session().await.unwrap();
        let mut scope = TransactionScope::start(&mut session).await.unwrap();
        let row = scope
            .find_one(&self.sandboxes, doc! {"_id": current.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let owner_epoch = match retained_command_epoch(&row).unwrap() {
            0 if current.operation_lease().is_none() => 1,
            0 => panic!("updated runtime lost its receiver epoch"),
            epoch => epoch,
        };
        let (session, _, lease) = self
            .stage_retained_pause_with_agents_at(
                scope,
                current,
                RetainedPause {
                    operation_id: "fixture-pause-updated-sandbox",
                    owner_member: "fixture-member",
                    owner_epoch,
                    at: &at,
                    cause: RetainedPauseCause::Manual,
                    notice: None,
                },
                Some(now),
            )
            .await
            .expect("Active update must remain eligible for Pause");
        assert!(matches!(
            commit_transaction(session).await,
            CommitOutcome::Committed
        ));
        let context = self
            .read_admitted_sandbox_operation(
                &current.id,
                layer2_core::sandbox_shard_id(current.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(context.lease, lease);
        context
    }

    pub(crate) async fn admit_updated_sandbox_revive_fixture(
        &self,
        current: &Sandbox,
        owner_member: &str,
        owner_epoch: u64,
    ) -> OperationContext {
        self.admit_named_revive_fixture(
            current,
            owner_member,
            owner_epoch,
            "fixture-revive-updated-sandbox",
        )
        .await
    }

    pub(crate) async fn admit_named_revive_fixture(
        &self,
        current: &Sandbox,
        owner_member: &str,
        owner_epoch: u64,
        operation_id: &str,
    ) -> OperationContext {
        use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
        use layer2_core::sandbox::SandboxReviveCause;
        let now = self
            .sandbox_phases(current.status.as_str())
            .server_time_ms()
            .await
            .unwrap();
        let at = super::rfc3339_from_millis(now).unwrap_or_else(|_| panic!("invalid fixture time"));
        let mut session = self.client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let (_, lease) = self
            .admit_same_image_revive_at(
                &mut session,
                current,
                SameImageRevive {
                    operation_id,
                    owner_member,
                    owner_epoch,
                    cause: SandboxReviveCause::ExplicitRequest,
                    at: &at,
                    pending_followup_update: None,
                },
                Some(now),
            )
            .await
            .unwrap_or_else(|_| panic!("the updated image must remain admissible for Revive"));
        assert!(matches!(
            commit_transaction(&mut session).await,
            CommitOutcome::Committed
        ));
        let context = self
            .read_admitted_sandbox_operation(
                &current.id,
                layer2_core::sandbox_shard_id(current.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(context.lease, lease);
        assert_eq!(context.owner_epoch, owner_epoch);
        context
    }
}
