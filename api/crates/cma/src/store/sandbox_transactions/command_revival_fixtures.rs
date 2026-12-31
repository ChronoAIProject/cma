//! Admit a retained reopen for the tests of this store.

use layer2_core::sandbox::Sandbox;

use super::*;
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use mongodb::bson::doc;

impl MongoSandboxStore {
    pub(crate) async fn admit_reopen_fixture(
        &self,
        at: &str,
    ) -> (
        Sandbox,
        layer2_core::sandbox::lifecycle::ActiveOpLease,
        layer2_core::sandbox::Agent,
        layer2_core::sandbox::agent_io::AdmittedAgentCommand,
        Vec<layer3_adapter::wire::v4::RetainedDirectoryTombstone>,
    ) {
        use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
        use crate::store::sandbox_maintenance::mongo_integration_tests::{
            insert_agent, ready_agent,
        };
        use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{
            record, work_tests::live_request,
        };
        use layer2_core::sandbox::agent_io::AgentCommandStore;
        use layer2_core::sandbox::{AgentStatus, SandboxReviveCause};
        use layer3_adapter::wire::v4::RetainedDirectoryTombstone;

        let paused = self
            .seed_retained_paused_sandbox("sbx_retained_batch")
            .await;
        let mut agent = ready_agent(&paused, "agt_retained_batch");
        agent.status = AgentStatus::Paused;
        insert_agent(self, &agent, at).await;
        let mut tx = self.client.start_session().await.unwrap();
        start_transaction(&mut tx).await.unwrap();
        let admission = self
            .admit_same_image_revive(
                &mut tx,
                &paused,
                SameImageRevive {
                    operation_id: "fixture-reopen",
                    owner_member: "fixture-member",
                    owner_epoch: 1,
                    cause: SandboxReviveCause::ExplicitRequest,
                    at,
                    pending_followup_update: None,
                },
            )
            .await;
        let (reviving, lease) = match admission {
            Ok(admitted) => admitted,
            Err(ApplyError::Domain(error)) => panic!("retained reopen admission: {error}"),
            Err(ApplyError::Driver(error)) => panic!("retained reopen admission: {error}"),
        };
        let tombstone = RetainedDirectoryTombstone {
            home_identity: reviving
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
            incarnation_id: "wkt_retired".into(),
            path: "/home/cma/retired".into(),
        };
        let entry = mongodb::bson::serialize_to_document(&tombstone).unwrap();
        let seeded = self
            .sandboxes
            .update_one(
                doc! { "_id": reviving.id.as_str() },
                doc! { "$set": { "pending_dir_tombstones": [entry] } },
            )
            .session(&mut tx)
            .await
            .unwrap();
        assert_eq!(seeded.matched_count, 1);
        let requested = match self
            .read_retained_reopen_tombstones(&mut tx, &reviving, lease.op_fence)
            .await
        {
            Ok(entries) => entries,
            Err(ApplyError::Domain(error)) => panic!("read retained reopen tombstones: {error}"),
            Err(ApplyError::Driver(error)) => panic!("read retained reopen tombstones: {error}"),
        };
        assert_eq!(requested, [tombstone]);
        assert!(matches!(
            commit_transaction(&mut tx).await,
            CommitOutcome::Committed
        ));
        // The command arrives during Reviving and joins this exact operation.
        let request = live_request(&agent, &reviving, "first-retained-input");
        let command = record(self.reserve_command(request).await.unwrap());
        (reviving, lease, agent, command, requested)
    }

    pub(crate) async fn replace_reopen_fixture_owner(
        &self,
        sandbox: &Sandbox,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    ) -> layer2_core::sandbox::lifecycle::ActiveOpLease {
        use cma_core_store::guarded::{preempt_with_fence, PreemptionOutcome};

        let successor = lease
            .take_over("successor-member".into(), lease.lease_until_ms)
            .unwrap();
        let mut tx = self.client.start_session().await.unwrap();
        start_transaction(&mut tx).await.unwrap();
        let replaced = preempt_with_fence(
            &self.sandboxes,
            &mut tx,
            sandbox.id.as_str(),
            mongodb::bson::serialize_to_document(&successor).unwrap(),
            doc! { "$set": { "owner_epoch": 2_i64 } },
        )
        .await
        .unwrap();
        assert_eq!(
            replaced,
            PreemptionOutcome::Applied {
                fence: successor.op_fence
            }
        );
        assert!(matches!(
            commit_transaction(&mut tx).await,
            CommitOutcome::Committed
        ));
        successor
    }
}
