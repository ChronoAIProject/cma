use std::sync::{Arc, Mutex};

use mongodb::{
    bson::{Bson, Document},
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client, Database,
};

use crate::store::MongoSandboxStore;

use super::command_witness::{discovery_predicates, execution_stats_command, requires_shard_scope};

pub(super) struct Fixture {
    pub(super) db: Database,
    pub(super) store: MongoSandboxStore,
    commands: Arc<Mutex<Vec<Document>>>,
}

impl Fixture {
    pub(super) async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
            .expect("use the disposable Mongo contract runner");
        let name = format!("cma_e2_routing_{}", uuid::Uuid::new_v4().simple());
        let mut options = ClientOptions::parse(uri).await.unwrap();
        let commands = Arc::new(Mutex::new(Vec::new()));
        let captured = commands.clone();
        let fixture_db = name.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                if event.db == fixture_db
                    && matches!(
                        event.command_name.as_str(),
                        "find" | "aggregate" | "count" | "distinct" | "findAndModify" | "update"
                    )
                {
                    captured.lock().unwrap().push(event.command);
                }
            }
        }));
        let client = Client::with_options(options).unwrap();
        let db = client.database(&name);
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        Self {
            db,
            store,
            commands,
        }
    }

    pub(super) fn take_commands(&self, collection: &str) -> Vec<Document> {
        std::mem::take(&mut *self.commands.lock().unwrap())
            .into_iter()
            .filter(|command| {
                command.iter().next().and_then(|(_, value)| value.as_str()) == Some(collection)
            })
            .collect()
    }

    pub(super) async fn assert_scoped_queries(
        &self,
        lane: &str,
        members: usize,
        collection: &str,
        buckets: &[u16],
    ) -> usize {
        let observed = self.take_commands(collection);
        let count = observed.len();
        assert!(!observed.is_empty(), "{lane} did not query {collection}");
        // Each page probes lease holders before discovering work in the same buckets.
        let discovery = match lane {
            "Sandbox" => Some(("op_lease.owner_member", "find")),
            "Agent" | "Agent paced" | "Agent ownership-aware" => {
                Some(("op_lease.owner_member", "aggregate"))
            }
            "Outbox" => Some(("claim.member", "find")),
            "Workspace" | "Reconciliation" => None,
            _ => panic!("unknown discovery lane {lane}"),
        };
        if let Some((holder, command)) = discovery {
            for page in observed.chunks(2) {
                assert_eq!(page.len(), 2, "incomplete {lane} discovery page");
                assert_eq!(page[0].get_str("distinct").unwrap(), collection);
                assert_eq!(page[0].get_str("key").unwrap(), holder);
                assert_eq!(page[1].get_str(command).unwrap(), collection);
            }
        }
        for query in observed {
            match discovery_predicates(&query) {
                Ok(predicates) => {
                    assert!(predicates
                        .iter()
                        .all(|predicate| requires_shard_scope(predicate, buckets)));
                }
                Err(error) => panic!("{lane} discovery command for {collection}: {error}"),
            }
            let command = execution_stats_command(query);
            let plan = self.db.run_command(command.clone()).await.unwrap();
            let (root, final_stage) = if let Ok(stages) = plan.get_array("stages") {
                let cursor = stages
                    .first()
                    .and_then(Bson::as_document)
                    .and_then(|stage| stage.get_document("$cursor").ok())
                    .expect("aggregation explain has an input cursor");
                let final_stage = stages.last().and_then(Bson::as_document);
                (cursor, final_stage)
            } else {
                (&plan, None)
            };
            let stats = root.get_document("executionStats").unwrap();
            let planner = root.get_document("queryPlanner").unwrap();
            let returned = final_stage
                .filter(|stage| !stage.contains_key("$cursor"))
                .unwrap_or(stats)
                .get("nReturned")
                .and_then(integer)
                .expect("explain reports returned rows");
            println!(
                "{lane} members={members} scopes={} keys={:?} documents={:?} rows={returned}\nquery={command:?}\nwinning_plan={:?}",
                buckets.len(),
                stats.get("totalKeysExamined"),
                stats.get("totalDocsExamined"),
                planner.get("winningPlan"),
            );
        }
        count
    }
}

fn integer(value: &Bson) -> Option<i64> {
    value.as_i64().or_else(|| value.as_i32().map(i64::from))
}
