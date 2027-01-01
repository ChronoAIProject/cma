use super::*;
use crate::store::sandbox_mongo_integration_tests::seed_pending_ordinary_sandbox_work;
use mongodb::{event::command::CommandEvent, event::EventHandler, options::ClientOptions};
use std::sync::{Arc, Mutex};

type Observer = Arc<Mutex<Option<Box<dyn FnMut(&CommandEvent) + Send>>>>;

pub(super) struct Fixture {
    pub(super) admin: Client,
    pub(super) store: MongoSandboxStore,
    pub(super) independent: MongoSandboxStore,
    pub(super) name: String,
    pub(super) app: String,
    commands: Arc<Mutex<Vec<Document>>>,
    pub(super) events: Arc<Mutex<Vec<CommandEvent>>>,
    pub(super) observer: Observer,
}

impl Fixture {
    pub(super) async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("CHRONO_TEST_MONGODB_FAILPOINT_URI must name a disposable replica set");
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let app = format!("m4-work-fence-{suffix}");
        let name = format!("m4_work_fence_{suffix}");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let commands = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::clone(&commands);
        let events = Arc::new(Mutex::new(Vec::new()));
        let replies = events.clone();
        let observer: Observer = Arc::default();
        let callback = observer.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event: CommandEvent| {
            replies.lock().unwrap().push(event.clone());
            if let CommandEvent::Failed(failure) = &event {
                if failure.command_name == "createIndexes" {
                    let code = match failure.failure.kind.as_ref() {
                        mongodb::error::ErrorKind::Command(error) => Some(error.code),
                        _ => None,
                    };
                    eprintln!("fixture_index_command_failed code={code:?}");
                }
            }
            if let Some(callback) = callback.lock().unwrap().as_mut() {
                callback(&event);
            }
            if let CommandEvent::Started(event) = event {
                observed.lock().unwrap().push(event.command);
            }
        }));
        let client = Client::with_options(options).unwrap();
        let reuse =
            std::env::var("CHRONO_TEST_WORKSPACE_RENEWAL_FENCE_REUSE").as_deref() == Ok("true");
        let store = MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .with_renewable_work(true)
            .with_workspace_renewal_fence_reuse(reuse);
        let independent = MongoSandboxStore::open(&admin, &name)
            .await
            .unwrap()
            .with_renewable_work(true);
        Self {
            admin,
            store,
            independent,
            name,
            app,
            commands,
            events,
            observer,
        }
    }

    pub(super) async fn fail(&self, command: &str, times: i32, unknown_commit: bool) {
        let mut data = doc! {"failCommands":[command]};
        if unknown_commit {
            data.insert(
                "writeConcernError",
                doc! {
                    "code":50_i32, "codeName":"MaxTimeMSExpired",
                    "errmsg":"ambiguous work-authority publication commit",
                },
            );
        } else {
            data.insert("errorCode", 112_i32);
            data.insert("errorLabels", vec!["TransientTransactionError"]);
        }
        self.fail_command(times, data).await;
    }

    pub(super) async fn fail_command(&self, times: i32, mut data: Document) {
        data.insert("appName", &self.app);
        self.reset_trace();
        self.admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint":"failCommand", "mode":{"times":times}, "data":data,
            })
            .await
            .unwrap();
    }

    pub(super) async fn clear(&self) {
        self.admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint":"failCommand", "mode":"off",
            })
            .await
            .expect("disable failpoint before observations and assertions");
    }

    pub(super) async fn drop_database(&self) {
        let sessions = self
            .starts()
            .iter()
            .filter_map(|command| command.get_document("lsid").ok().cloned())
            .collect::<Vec<_>>();
        if !sessions.is_empty() {
            self.admin
                .database("admin")
                .run_command(doc! {"killSessions":sessions})
                .await
                .unwrap();
        }
        self.admin.database(&self.name).drop().await.unwrap();
    }

    pub(super) fn reset_trace(&self) {
        self.commands.lock().unwrap().clear();
        self.events.lock().unwrap().clear();
    }

    pub(super) fn starts(&self) -> Vec<Document> {
        self.commands
            .lock()
            .unwrap()
            .iter()
            .filter(|command| command.get_bool("startTransaction").ok() == Some(true))
            .cloned()
            .collect()
    }

    pub(super) async fn claimed_authority(&self) -> Sandbox {
        let authority =
            crate::store::sandbox_mongo_integration_tests::sandbox("sbx_ordinary_work_fence");
        self.independent
            .create_sandbox(authority.clone())
            .await
            .unwrap();
        seed_pending_ordinary_sandbox_work(&self.independent, &authority.id).await;
        self.independent
            .claim_sandbox_work(&authority.id, "worker", now(), work_lease_deadline())
            .await
            .unwrap()
            .unwrap()
    }

    pub(super) async fn phase(&self) -> (Sandbox, Vec<Agent>, SandboxLifecycleMutation) {
        use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::stage_pause;
        use layer2_core::sandbox::store::{SandboxLifecycleAgentScope, SandboxMutationGuard};

        let (parent, agents) = active_pause_fixture(&self.independent, "maintenance_hold").await;
        let at = now();
        let mut session = self.independent.client.start_session().await.unwrap();
        let (session, _, lease) = stage_pause(
            &self.independent,
            &mut session,
            &parent,
            "maintenance-hold",
            &at,
        )
        .await
        .unwrap();
        assert!(matches!(
            commit_transaction(session).await,
            CommitOutcome::Committed
        ));
        seed_pending_ordinary_sandbox_work(&self.independent, &parent.id).await;
        let claimed = self
            .independent
            .claim_sandbox_work(&parent.id, "worker", now(), work_lease_deadline())
            .await
            .unwrap()
            .unwrap();
        let mut next = claimed.clone();
        let at = now();
        next.retry_lifecycle(at.clone(), &lease.owner_member, lease.op_fence, at.clone())
            .unwrap();
        let mutation = SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&claimed),
            sandbox: next,
            agents: vec![],
            agent_scope: SandboxLifecycleAgentScope::Touched,
            appended_at: at,
            events: vec![],
        };
        (claimed, agents, mutation)
    }

    pub(super) async fn observations(
        &self,
        claimed: &Sandbox,
        agents: &[Agent],
    ) -> (Option<Sandbox>, Vec<Agent>, Vec<usize>, usize) {
        let sandbox = self.independent.get_sandbox(&claimed.id).await.unwrap();
        let mut current = Vec::new();
        let mut logs = Vec::new();
        for agent in agents {
            current.push(
                self.independent
                    .get_agent(&agent.id)
                    .await
                    .unwrap()
                    .unwrap(),
            );
            logs.push(
                self.independent
                    .agent_log(&agent.id, 0, 10)
                    .await
                    .unwrap()
                    .len(),
            );
        }
        let events = self
            .independent
            .sandbox_events(&claimed.id, 0, 20)
            .await
            .unwrap()
            .len();
        (sandbox, current, logs, events)
    }
}

pub(super) fn now() -> String {
    layer2_core::rfc3339_at(std::time::SystemTime::now())
}
