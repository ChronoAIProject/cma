use super::*;
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;

#[derive(Default, Clone)]
pub(super) struct Observation {
    pub armed: bool,
    pub commits: usize,
    pub update_failures: usize,
    pub readback_injected: bool,
}

pub(super) struct ProbeFixture {
    pub h: Harness<MongoSandboxStore>,
    pub skills: Arc<ScriptedSkills>,
    /// The admitted skill before the scoped worker claims it.
    pub pending: Agent,
    pub admin: Client,
    pub app: String,
    pub database: String,
    pub observation: Arc<Mutex<Observation>>,
    pub faults: Arc<super::super::skill_material_tests::MutationFaults>,
    /// The receiver that started the Agent. It still holds that Agent.
    pub owner: Arc<OwnershipCoordinator>,
    /// The scoped worker of that receiver, which also executes owner cleanup.
    pub startup: Arc<AgentWorker>,
    /// The receiver's ownership-enabled store for scoped worker operations.
    pub scoped: Arc<MongoSandboxStore>,
}

/// Numbered startup runs only under an acquired receiver. The probes keep the
/// original store; the Owner case reuses this member's authority.
pub(super) const STARTUP_MEMBER: &str = "skill-fence-owner";

pub(super) async fn clear(admin: &Client) {
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": "off"
        })
        .await
        .unwrap();
}

pub(super) async fn create(case: Case, segmented: bool) -> ProbeFixture {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let app = format!("skill-fence-publication-{suffix}");
    let database = format!("cma_skill_fence_publication_{suffix}");
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let observation = Arc::new(Mutex::new(Observation::default()));
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let state = observation.clone();
    let event_app = app.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let mut observed = state.lock().unwrap();
        if !observed.armed {
            return;
        }
        let completed = match event {
            CommandEvent::Started(e) => {
                if e.command_name == "commitTransaction" {
                    observed.commits += 1;
                }
                false
            }
            CommandEvent::Failed(e) => {
                if e.command_name == "update" {
                    observed.update_failures += 1;
                }
                e.command_name == "commitTransaction"
            }
            CommandEvent::Succeeded(e) => e.command_name == "commitTransaction",
            _ => false,
        };
        if matches!(case, Case::FailedReadback)
            && completed
            && observed.commits == 5
            && !observed.readback_injected
        {
            // A synchronous event hook establishes ordering before receipt reads.
            // The independent runtime/client avoids blocking this client's IO loop.
            let (uri, app) = (uri.clone(), event_app.clone());
            std::thread::spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(async move {
                        let admin = Client::with_uri_str(uri).await.unwrap();
                        admin
                            .database("admin")
                            .run_command(doc! {
                                "configureFailPoint":"failCommand", "mode":{"times":100_i32},
                                "data":{"failCommands":["find"],"appName":app,"errorCode":1_i32}
                            })
                            .await
                            .unwrap();
                    });
            })
            .join()
            .unwrap();
            observed.readback_injected = true;
        }
    }));
    let client = Client::with_options(options).unwrap();
    let store = Arc::new(
        MongoSandboxStore::open(&client, &database)
            .await
            .unwrap()
            .with_segment_adoption_enabled(segmented),
    );
    let material = super::super::runtime_skill("7.0", 'a', "archive");
    let skills = ScriptedSkills::new([Ok(vec![]), Ok(vec![material])]);
    let mut h = Harness::with_store_services_home(store, skills.clone(), 1, None, true).await;
    h.now = SystemTime::now();
    let (owner, startup, scoped) = scoped_startup(&mut h, &client, &database, skills.clone()).await;
    let admitted = h.admit("lv2-publication-probe", vec![]).await;
    for _ in 0..250 {
        let current = h.stored(&admitted.id).await;
        if current.status == AgentStatus::Ready && current.work.is_settled() {
            break;
        }
        startup
            .run_one(&admitted.id, SystemTime::now())
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    h.store = Arc::new(
        MongoSandboxStore::open(&client, &database)
            .await
            .unwrap()
            .with_segment_adoption_enabled(segmented),
    );
    let ready = h.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.work.is_settled());
    if segmented {
        crate::store::skill_result_test_support::enable_segments(&h.store, &ready).await;
    }
    AgentOperationService::new(h.store.clone(), h.registry.clone())
        .install_skill(
            &Caller::new(
                ready.owner.clone(),
                Authorization::new([Capability::UseOwnSandboxes]),
            ),
            &ready.id,
            SkillRef {
                source: SkillSource::Ornn,
                id: SkillId::new("research"),
                version: Some("7.0".into()),
            },
        )
        .await
        .unwrap();
    crate::store::skill_result_test_support::assert_format(&h.store, &ready.id, segmented).await;
    h.backend.record_install_skill_requests();
    let faults = super::super::skill_material_tests::attach_mutation_faults(&mut h, skills.clone());
    if matches!(case, Case::Refusal) {
        faults.refuse_skill(AdapterError::Rejected("synthetic skill refusal".into()));
    }
    h.now = SystemTime::now();
    let pending = h.stored(&ready.id).await;
    ProbeFixture {
        h,
        skills,
        pending,
        admin,
        app,
        database,
        observation,
        faults,
        owner,
        startup,
        scoped,
    }
}

async fn scoped_startup(
    h: &mut Harness<MongoSandboxStore>,
    client: &Client,
    database: &str,
    skills: Arc<ScriptedSkills>,
) -> (
    Arc<OwnershipCoordinator>,
    Arc<AgentWorker>,
    Arc<MongoSandboxStore>,
) {
    use crate::sandbox::agent_worker::support::effects::ScopedAgentOperations;
    use crate::sandbox::live_agents::LiveAgentRegistry;

    let ownership = Arc::new(MongoAgentOwnership::open(client, database).await.unwrap());
    let owner = OwnershipCoordinator::register(
        ownership,
        Member {
            instance_id: STARTUP_MEMBER.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://owner.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    let store = Arc::new(
        (*h.store)
            .clone()
            .enable_agent_ownership(STARTUP_MEMBER.into())
            .await
            .unwrap(),
    );
    h.store = store.clone();
    let registry = Arc::new(LiveAgentRegistry::default());
    registry.install_ownership(owner.clone());
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: h.adapter.clone(),
            skills,
            registry: registry.clone(),
            updates: h.updates.clone(),
            operations: AgentOperationService::new(store.clone(), registry),
        },
        AgentWorkerConfig::new(STARTUP_MEMBER, DEPLOYMENT_ID).with_ownership(Some(owner.clone())),
    );
    worker
        .install_scoped_operations(
            ScopedAgentOperations {
                controls: worker.mongo_controls(store.clone()),
                connections: worker.scoped_connections(store.clone()),
            },
            store.scoped_agent_startup_writes().unwrap(),
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    (owner, worker, store)
}
