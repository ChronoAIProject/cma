use super::*;
use crate::trigger::{
    LaunchResourceDriver, LaunchResourceEffect, LaunchResourceError, LaunchWorker,
    LaunchWorkerConfig,
};
use layer2_core::sandbox::store::SandboxStore;

struct Driver(Arc<Fixture>);
#[async_trait::async_trait]
impl LaunchResourceDriver for Driver {
    async fn trigger_revision(
        &self,
        id: &TriggerId,
        digest: &str,
    ) -> Result<Option<TriggerRevision>, LaunchResourceError> {
        Ok(self
            .0
            .seed
            .store
            .trigger_revision(id, digest)
            .await
            .unwrap())
    }
    async fn frozen_profiles(
        &self,
        target: &TriggerTarget,
    ) -> Result<ResolvedTriggerProfiles, LaunchResourceError> {
        Ok(self
            .0
            .seed
            .profiles
            .read_trigger_profiles(target)
            .await
            .unwrap())
    }
    async fn orchestration_paused(&self) -> Result<bool, LaunchResourceError> {
        Ok(false)
    }
    async fn requirements(
        &self,
        _: &SubjectId,
        services: &[ServiceId],
    ) -> Result<Vec<ServiceRequirement>, LaunchResourceError> {
        Ok(services
            .iter()
            .map(|id| ServiceRequirement {
                service: id.clone(),
                state: ServiceRequirementState::Satisfied,
            })
            .collect())
    }
    async fn sandbox(
        &self,
        id: &layer2_core::SandboxId,
    ) -> Result<Option<Sandbox>, LaunchResourceError> {
        Ok(self.0.resources.get_sandbox(id).await.unwrap())
    }
    async fn workspace(
        &self,
        id: &layer2_core::WorkspaceId,
    ) -> Result<Option<Workspace>, LaunchResourceError> {
        Ok(self.0.resources.get_workspace(id).await.unwrap())
    }
    async fn agent(&self, id: &layer2_core::AgentId) -> Result<Option<Agent>, LaunchResourceError> {
        Ok(self.0.resources.get_agent(id).await.unwrap())
    }
    async fn matching_workspace(
        &self,
        _: &SubjectId,
        _: &layer2_core::SandboxId,
        _: &layer2_core::WorkspaceProfileId,
    ) -> Result<Option<Workspace>, LaunchResourceError> {
        panic!("resolved workspace must not be selected again")
    }
    async fn apply(&self, effect: LaunchResourceEffect) -> Result<String, LaunchResourceError> {
        let LaunchResourceEffect::CreateAgent {
            initiation,
            request,
            reuse_existing,
            ..
        } = effect
        else {
            panic!("only the retained Agent effect is pending")
        };
        let initiation = *initiation.unwrap();
        let launch = self
            .0
            .seed
            .store
            .launch(initiation.launch_id(), &self.0.identity.caller.subject)
            .await
            .unwrap()
            .unwrap();
        let mut admission = self.0.admission(&launch).await;
        admission.first_message = request.first_message.map(|text| {
            FirstMessageRecord::new(
                admission.creation_key.clone(),
                text,
                admission.event_at.clone(),
            )
            .unwrap()
        });
        Ok(self
            .0
            .resources
            .admit_agent_with_trigger_initiator(admission, initiation, reuse_existing)
            .await
            .unwrap()
            .creation()
            .agent
            .id
            .to_string())
    }
}

#[tokio::test]
#[ignore = "requires an owned disposable Mongo replica set"]
async fn trigger_common_real_launch_worker_settles_bound_effect_and_projects_shared_completion() {
    run_launch_after_admission(false, false).await;
}

#[tokio::test]
#[ignore = "requires an owned disposable Mongo replica set"]
async fn operator_stop_keeps_an_admitted_launch_and_common_first_message_exactly_once() {
    run_launch_after_admission(true, false).await;
}

#[tokio::test]
#[ignore = "requires an owned disposable Mongo replica set"]
async fn trigger_common_launch_follows_an_unclear_first_message_that_arrived() {
    run_launch_after_admission(false, true).await;
}

// This scenario nests the real worker, admission and output roots. Allocate its
// state before polling so the test wrappers do not duplicate it on their stacks.
fn run_launch_after_admission(
    stopped: bool,
    unclear: bool,
) -> impl std::future::Future<Output = ()> {
    Box::pin(run_launch_scenario(stopped, unclear))
}

// The Launch waits while its message has no clear result, and is read through
// the index for due work.
async fn wait_for_unclear_message(
    f: &Fixture,
    worker: &LaunchWorker,
    launch: &Launch,
    now: std::time::SystemTime,
) {
    let later = |seconds| now + std::time::Duration::from_secs(seconds);
    assert!(worker.run_scheduled(&launch.id, later(1)).await.unwrap());
    let read = || async {
        f.seed
            .store
            .launch(&launch.id, &launch.owner)
            .await
            .unwrap()
            .unwrap()
    };
    let waiting = read().await;
    assert!(waiting.awaits_message_result());
    assert!(!worker.run_scheduled(&launch.id, later(3)).await.unwrap());
    assert_eq!(
        worker.review_first_messages(None, later(3)).await.unwrap(),
        None
    );
    assert_eq!(read().await, waiting);
    let explained = f
        .seed
        .client
        .database(&f.seed.database)
        .run_command(doc! {
            "explain": {
                "find": "trigger_launches",
                "filter": cma_trigger::launch_store_due::unclear_message_filter(Some(
                    &layer2_core::trigger_domain::LaunchReviewPlace {
                        ready_at: String::new(),
                        id: launch.id.clone(),
                    },
                )),
                "sort": { "work_ready_at": 1, "work_lease_expires_at": 1, "_id": 1 },
                "limit": 32,
            },
            "verbosity": "executionStats",
        })
        .await
        .unwrap();
    let plan = explained
        .get_document("queryPlanner")
        .unwrap()
        .get_document("winningPlan")
        .unwrap()
        .to_string();
    assert!(plan.contains("trigger_launches_due_work"), "{plan}");
    assert!(!plan.contains("COLLSCAN"), "{plan}");
    assert!(!plan.contains("\"SORT\""), "{plan}");
    let stats = explained.get_document("executionStats").unwrap();
    assert_eq!(stats.get_i32("nReturned").unwrap(), 1);
}

/// Put unusable copies before the Launch. Those without a usable key have no
/// place in the walk. The one with a damaged record has one.
async fn put_unusable_launches_first(f: &Fixture, launch: &Launch) {
    use mongodb::bson::{Bson, Document};
    let launches = f
        .seed
        .client
        .database(&f.seed.database)
        .collection::<Document>("trigger_launches");
    let stored = launches
        .find_one(doc! {"_id": launch.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let early = || Bson::String("2020-01-01T00:00:00Z".into());
    for (index, (name, value)) in [
        ("work_ready_at", Some(early())),
        ("work_ready_at", None),
        ("work_ready_at", Some(Bson::Null)),
        ("work_ready_at", Some(Bson::Int32(7))),
        ("work_ready_at", Some(Bson::Array(vec![early()]))),
        ("owner", Some(Bson::Int32(7))),
        ("owner", None),
        ("_id", Some(Bson::Int32(7))),
        (
            "work_lease_expires_at",
            Some(Bson::Array(vec![Bson::MinKey, Bson::Null])),
        ),
        ("work_lease_expires_at", None),
    ]
    .into_iter()
    .enumerate()
    {
        let mut copy = stored.clone();
        copy.insert("_id", format!("lch_damaged_{index}"));
        copy.insert("work_ready_at", early());
        copy.insert("command_key_hash", format!("{index:064}"));
        match value {
            Some(value) => copy.insert(name, value),
            None => copy.remove(name),
        };
        launches.insert_one(copy).await.unwrap();
    }
    let page = f.seed.store.unclear_first_messages(None, 32).await.unwrap();
    let named = page
        .iter()
        .map(|review| (review.place.id.as_str(), &review.owner))
        .collect::<Vec<_>>();
    assert_eq!(
        named,
        [
            ("lch_damaged_0", &launch.owner),
            // A missing lease is no lease.
            ("lch_damaged_9", &launch.owner),
            (launch.id.as_str(), &launch.owner),
        ]
    );
}

/// Hold up the next reads of one collection of this database.
async fn delay_reads(f: &Fixture, collection: &str, reads: i32, millis: i32) {
    f.seed
        .client
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": reads },
            "data": {
                "failCommands": ["find"],
                "namespace": format!("{}.{collection}", f.seed.database),
                "blockConnection": true,
                "blockTimeMS": millis,
            },
        })
        .await
        .unwrap();
}

/// The Launch follows its message although other ones are slow or unusable.
async fn follow_past_slow_launches(
    f: &Fixture,
    worker: &LaunchWorker,
    launch: &Launch,
    now: std::time::SystemTime,
) {
    put_unusable_launches_first(f, launch).await;
    let read = || async {
        f.seed
            .store
            .launch(&launch.id, &launch.owner)
            .await
            .unwrap()
            .unwrap()
    };
    // Its own receipt takes longer than one Launch may take.
    delay_reads(f, "trigger_launch_input_protocols", 1, 4_000).await;
    assert_eq!(worker.review_first_messages(None, now).await.unwrap(), None);
    assert!(read().await.awaits_message_result());
    // The list and the Launch before it are slow.
    delay_reads(f, "trigger_launches", 2, 4_000).await;
    assert_eq!(worker.review_first_messages(None, now).await.unwrap(), None);
    assert!(!read().await.awaits_message_result());
}

async fn run_launch_scenario(stopped: bool, unclear: bool) {
    let (f, launch, admitted) = pending().await;
    if stopped {
        use layer2_core::admission::AdmissionControlStore;
        crate::store::admission_control::MongoAdmissionControlStore::open(
            &f.seed.client,
            &f.seed.database,
        )
        .await
        .unwrap()
        .change(
            0,
            &SubjectId::new("operator"),
            "contain new work",
            true,
            100,
        )
        .await
        .unwrap();
    }
    let f = Arc::new(f);
    let worker = LaunchWorker::new(
        Arc::new(f.seed.store.clone()),
        Arc::new(Driver(f.clone())),
        LaunchWorkerConfig::new("launch-worker"),
    );
    // Reclaim the prior crashed effect without waiting on wall time.
    let now = std::time::SystemTime::now() + std::time::Duration::from_secs(61);
    assert!(worker.run_one(&launch.id, now).await.unwrap());
    let durable = f
        .seed
        .store
        .launch(&launch.id, &launch.owner)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(durable.work.step, LaunchWorkStep::WaitForAgent);
    assert!(durable.work.effect.is_none());
    assert!(durable.input_binding_sha256.is_some());
    assert_eq!(durable.initiation, launch.initiation);
    let agent = f
        .resources
        .get_agent(durable.resolution.agent.id().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.owner, launch.owner);
    assert_eq!(agent.workspace_id, admitted.workspace_id);
    assert_eq!(agent.creation_key, admitted.creation_key);
    assert_eq!(agent.origin, admitted.origin);
    let first_message = agent.conversation.first_message.as_ref().unwrap();
    assert_eq!(first_message.origin_key, admitted.creation_key);
    let payload_sha256 = first_message.payload_sha256.clone();
    let receipt = first_message
        .common_binding
        .as_ref()
        .unwrap()
        .receipt()
        .clone();
    let agent = f
        .publish_trigger_startup(&agent, "worker-common-input", Some(&receipt))
        .await;
    let runtime = Runtime::new(false, unclear);
    let operations = AgentOperationService::new(f.resources.clone(), runtime.clone());
    let claim = f
        .resources
        .claim_next_command(CommandClaimRequest {
            agent_id: agent.id.clone(),
            holder: "common-worker".into(),
            now: layer2_core::now_rfc3339(),
            expires_at: expiry(),
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.receipt, receipt);
    let sent = operations.execute_trigger_claim(&claim).await;
    assert_eq!(sent.is_err(), unclear);
    if unclear {
        wait_for_unclear_message(&f, &worker, &launch, now).await;
    }
    DurableAgentUpdateRecorder::new(f.resources.clone())
        .record_update(
            &agent.id,
            1,
            &mut AgentMessageAssembly::default(),
            &layer3_adapter::ConversationUpdate::TurnEnded(layer3_adapter::PromptResponse::new(
                layer3_adapter::TurnStopReason::EndTurn,
            )),
            layer2_core::now_rfc3339(),
        )
        .await
        .unwrap();
    let now = if unclear {
        let now = now + std::time::Duration::from_secs(4);
        follow_past_slow_launches(&f, &worker, &launch, now).await;
        now
    } else {
        now
    };
    assert!(worker
        .run_scheduled(&launch.id, now + std::time::Duration::from_secs(1))
        .await
        .unwrap());
    let durable = f
        .seed
        .store
        .launch(&launch.id, &launch.owner)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        durable.first_message,
        FirstMessageDelivery::Completed,
        "state={:?}, work={:?}, error={:?}",
        durable.state,
        durable.work.step,
        durable.failure
    );
    let evidence = durable.first_message_evidence.as_ref().unwrap();
    assert_eq!(evidence.agent_id, agent.id);
    assert_eq!(evidence.origin_key, admitted.creation_key);
    assert_eq!(evidence.payload_sha256, payload_sha256);
    assert_eq!(runtime.sends.load(Ordering::SeqCst), 1);
    let command = f
        .resources
        .reconcile_command(&receipt.envelope.command_id)
        .await
        .unwrap();
    assert_eq!(command.status, AgentResponseStatus::Completed);
    assert_eq!(command.receipt, receipt);
    assert!(!worker
        .run_scheduled(&launch.id, now + std::time::Duration::from_secs(2))
        .await
        .unwrap());
    assert_eq!(runtime.sends.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.resources
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    f.seed
        .client
        .database(&f.seed.database)
        .drop()
        .await
        .unwrap();
}
