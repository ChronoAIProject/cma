use super::*;
use layer2_core::sandbox::{AgentLogKind, AgentTitle, AgentTitleStore, SetAgentTitleOutcome};

const TITLE: &str = "Owner title during Open";

pub(super) async fn set_owner_title(store: &MongoSandboxStore, agent: &Agent, at: &str) {
    assert_eq!(
        store
            .set_user_agent_title(&agent.id, &AgentTitle::new(TITLE).unwrap(), at.into())
            .await
            .unwrap(),
        SetAgentTitleOutcome::Set
    );
}

pub(super) async fn assert_ready_title(store: &MongoSandboxStore, claimed: &Agent, at: &str) {
    let ready = store.get_agent(&claimed.id).await.unwrap().unwrap();
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.title.as_deref(), Some(TITLE));
    assert_eq!(ready.updated_at, at);
    assert_eq!(ready.revision, claimed.revision + 2);
    assert_eq!(
        ready.conversation.last_seq,
        claimed.conversation.last_seq + 3
    );
    let logs = store
        .agent_log_range(
            &claimed.id,
            claimed.conversation.last_seq,
            ready.conversation.last_seq,
            3,
        )
        .await
        .unwrap();
    assert!(matches!(
        &logs[..],
        [
            title,
            AgentLogEntry { kind: AgentLogKind::ConversationOpened { .. }, .. },
            AgentLogEntry { kind: AgentLogKind::StatusChanged { to: AgentStatus::Ready, .. }, .. },
        ] if title.appended_at == at
            && title.kind == (AgentLogKind::TitleSet { title: TITLE.into(), source: "user".into() })
    ));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn startup_ready_refuses_an_unrelated_log_before_the_owner_title() {
    use crate::store::agent_admission::mongo_integration_tests::c3b_idle_startup_fixture;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{
        AgentStartupPublication, AgentWorkDiscovery, StartupWorkFilter,
    };

    let (client, database, store, admission) =
        c3b_idle_startup_fixture("ready_title_refusal").await;
    let agent = store.get_agent(&admission.agent_id).await.unwrap().unwrap();
    let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
    let scope = WorkScope {
        member_instance_id: "fixture-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let now = std::time::SystemTime::now();
    let holds = Default::default();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    let claim = store
        .claim_in(&scope, &page.candidates[0], now, None)
        .await
        .map_err(|error| error.store_error)
        .unwrap()
        .unwrap();
    let proof = startup::startup_ready_proof(&store, &claim).await;
    let at = layer2_core::rfc3339_at(now);
    let unrelated = store
        .append_agent_log(
            &claim.agent.id,
            at.clone(),
            AgentLogKind::ModeChanged {
                mode: "fixture".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(unrelated.seq, claim.agent.conversation.last_seq + 1);
    let mut edited = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
    let previous = edited.revision;
    edited.revision += 1;
    // Match the sequence and revision deltas of two title writes so the
    // unrelated kind, rather than the counters, decides the refusal.
    store.save_agent(previous, edited.clone()).await.unwrap();
    set_owner_title(&store, &edited, &at).await;
    let before = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
    assert_eq!(before.revision, claim.agent.revision + 2);
    assert_eq!(
        before.conversation.last_seq,
        claim.agent.conversation.last_seq + 2
    );
    assert_eq!(before.operation_lease(), Some(&claim.lease));
    assert_eq!(
        store
            .publish_startup_ready(&claim, &proof, &at)
            .await
            .unwrap(),
        AgentStartupPublication::Superseded
    );
    assert_eq!(
        store.get_agent(&claim.agent.id).await.unwrap(),
        Some(before)
    );
    client.database(&database).drop().await.unwrap();
}
