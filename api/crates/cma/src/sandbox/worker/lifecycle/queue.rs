use layer2_core::ids::AgentCommandId;
use mongodb::bson::{doc, DateTime, Document};
use std::sync::Arc;

use super::SandboxWorker;
use crate::store::{
    stale_turns::{Candidate, Observation, ProofBudget, StaleTurnStore},
    MongoSandboxStore,
};

impl SandboxWorker {
    /// Op 7 has released this command. C4 owns its one durable dispatch and
    /// holds uncertain delivery across worker restart and the stale-turn scan.
    pub(in crate::sandbox) async fn assert_uncertain_retained_command_stays_fenced(
        store: Arc<MongoSandboxStore>,
        database: &mongodb::Database,
        command: &AgentCommandId,
    ) {
        let row = database
            .collection::<Document>("agent_commands")
            .find_one(doc! { "_id": command.as_str() })
            .await
            .unwrap()
            .unwrap();
        let now = DateTime::now();
        assert!(Candidate::from_row(&row, now).is_none());
        let due = DateTime::from_millis(now.timestamp_millis() + 16 * 60 * 1_000);
        let candidate = Candidate::from_row(&row, due).expect("the abandoned turn is old enough");
        assert!(matches!(
            StaleTurnStore::new(store)
                .observe(&candidate, due, &mut ProofBudget::default())
                .await
                .unwrap(),
            Observation::Hold("delivery_uncertain")
        ));
    }
}
