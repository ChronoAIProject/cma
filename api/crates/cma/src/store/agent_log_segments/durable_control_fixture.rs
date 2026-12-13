//! Install a small, certified segmented fixture from the lifecycle harness's
//! original logs. This prepares storage format, not a migration assertion.
use super::*;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::{store::AgentLogStore, Agent};
use mongodb::bson::{doc, serialize_to_document};

impl MongoSandboxStore {
    /// Format the retained source rows in place so restart sees the original
    /// Stop receipt and lease, plus certified evidence for the unfinished turn.
    pub(crate) async fn install_segmented_restart_history(&self, agent: &Agent) {
        let db = self.client.database(&self.agents.namespace().db);
        crate::store::skill_result_test_support::enable_segments(self, agent).await;
        let mut snapshot = self.client.start_session().snapshot(true).await.unwrap();
        let source = capture::capture(self, agent, &mut snapshot, capture::CaptureMode::Snapshot)
            .await
            .unwrap();
        let mut head = source.active_head().clone();
        head.revision = 1;
        self.segment_logs
            .heads
            .insert_one(serialize_to_document(&head).unwrap())
            .await
            .unwrap();
        let update = self.agents
            .update_one(
                doc! {"_id": agent.id.as_str(), "document_schema_version": 1_i64,
                      "revision": i64::try_from(agent.revision).unwrap(), "last_seq": head.last_seq},
                doc! {"$set": {"document_schema_version": 2_i64, "agent_log_format": FORMAT,
                      "agent_log_incarnation": &head.incarnation, "agent_log_head_revision": head.revision}},
            )
            .await
            .unwrap();
        assert_eq!(update.matched_count, 1);
        // This small legacy source fits in one physical unit.
        let id = agent.id.as_str();
        let audit_id = "restart-history";
        assert_eq!(
            audit::run_unit(&self.client, &db, id, audit_id, false)
                .await
                .unwrap(),
            "complete"
        );
        assert_eq!(
            audit::install(&self.client, &db, id, audit_id)
                .await
                .unwrap(),
            "installed"
        );
    }

    pub(crate) async fn install_segmented_control_fixture(&self, agent: &Agent) {
        let database = self.client.database(&self.agents.namespace().db);
        schema::migrate(&database).await.unwrap();
        let entries = self.agent_log(&agent.id, 0, 100).await.unwrap();
        assert_eq!(entries.len() as u64, agent.conversation.last_seq);
        self.agents
            .delete_one(doc! {"_id":agent.id.as_str()})
            .await
            .unwrap();
        self.agent_log
            .delete_many(doc! {"agent_id":agent.id.as_str()})
            .await
            .unwrap();
        let (installed, entries) =
            mongo_tests::fixtures::install(self, agent.clone(), entries, 0, 2).await;
        assert_eq!(installed, *agent);
        mongo_tests::fixtures::certify(self, agent, &entries).await;
        mongo_tests::fixtures::certify_output(self, agent, &entries).await;
    }
}
