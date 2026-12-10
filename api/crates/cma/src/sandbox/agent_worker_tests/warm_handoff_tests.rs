use super::first_message_contention_tests::scoped_startup::Fixture;
use super::skill_material_tests::worker_with_skills;
use super::*;
use layer2_core::sandbox::store::AgentStartupReady;
use mongodb::bson::{doc, Document};

pub(super) async fn prepared_native_session_reaches_ready_through_owned_home_intent() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let fixture = Fixture::new(mongodb::Client::with_uri_str(uri).await.unwrap()).await;
    let harness = &fixture.harness;
    let skills = ScriptedSkills::new([Err(AgentSkillResolutionError::Unavailable(
        "pinned skills must not require a catalog lookup".into(),
    ))]);
    skills.locators.lock().unwrap().push_back(Vec::new());
    let mut admitted = harness.admit("prepared-handoff", vec![]).await;
    let revision = admitted.revision;
    admitted.work.resolved_skills = Some(Vec::new());
    admitted.revision += 1;
    harness
        .store
        .save_agent(revision, admitted.clone())
        .await
        .unwrap();

    let lease = fixture.admitted_lease(&admitted.id).await;
    let key = lease
        .effect_keys(admitted.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    harness.backend.record_receiver_observations();
    let (opened, release) = harness
        .backend
        .pause_open_agent_complete_reply(&harness.runtime, key.as_str());
    let worker = worker_with_skills(&fixture, skills.clone());
    let id = admitted.id.clone();
    let mut attempt = tokio::spawn(async move { worker.run_one(&id, SystemTime::now()).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            outcome = opened => outcome.expect("receiver opened the original conversation"),
            outcome = &mut attempt => panic!("startup ended before Open: {outcome:?}"),
        }
    })
    .await
    .expect("Open reaches the receiver");

    let pending = harness.stored(&admitted.id).await;
    assert_eq!(pending.status, AgentStatus::Starting);
    assert!(pending.conversation.conversation_id.is_none());
    assert_eq!(pending.work.resolved_skills, Some(Vec::new()));

    let slot = AgentSlot::new(admitted.id.as_str());
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    let conversation = snapshot.agents[&slot].to_string();
    release.send(()).unwrap();
    assert!(attempt.await.unwrap().unwrap());

    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.work.is_settled());
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(conversation.as_str())
    );
    assert_eq!(ready.work.resolved_skills, Some(Vec::new()));
    assert_eq!(skills.calls.load(Ordering::Relaxed), 0);

    let opens = harness.backend.open_agent_complete_observations();
    assert_eq!(opens.len(), 1);
    let open = &opens[0];
    assert_eq!(open.request.request.rt_op_id, key.as_str());
    assert_eq!(
        open.request.provenance.as_ref().unwrap().originating_fence,
        lease.originating_fence()
    );
    let reply = open.response.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(reply.receipt.conversation_id.to_string(), conversation);
    let row = fixture
        .database
        .collection::<Document>("agents")
        .find_one(doc! { "_id": admitted.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    let witness = row.get_document("startup_ready_receipt").unwrap();
    assert_eq!(witness.get_str("operation_id").unwrap(), lease.op_id);
    let proof: AgentStartupReady =
        mongodb::bson::deserialize_from_document(witness.get_document("proof").unwrap().clone())
            .unwrap();
    assert_eq!(proof.effect_key, key.as_str());
    assert_eq!(proof.conversation_id, conversation);
    assert_eq!(
        witness.get_str("open_request_sha256").unwrap(),
        layer2_core::profiles::content_digest(&open.request.request).unwrap()
    );
    let worker = worker_with_skills(&fixture, skills.clone());
    assert!(!worker
        .run_one(&admitted.id, SystemTime::now())
        .await
        .unwrap());
    assert_eq!(harness.stored(&admitted.id).await, ready);
    assert_eq!(harness.backend.open_agent_complete_observations().len(), 1);
    fixture.database.drop().await.unwrap();
}
