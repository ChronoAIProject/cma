use super::contracts::proposal;
use super::*;
use crate::store::agent_log_segments::{schema, writer_gate};
use layer2_core::sandbox::store::AgentLogPublicationIdentity;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn repeated_failure_segmented_publication_keeps_head_and_exact_receipt() {
    let mut f = Fixture::new(500).await;
    let db = f.client.database(&f.name);
    schema::migrate(&db).await.unwrap();
    crate::store::migrations::agent_log_source_keys::prepare_for_test(&db).await;
    let mut session = f.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    writer_gate::replace(
        &db,
        writer_gate::GateName::Segments,
        0,
        writer_gate::Policy {
            enabled: true,
            agents: vec![f.agent.id.to_string()],
            ..Default::default()
        },
        &mut session,
    )
    .await
    .unwrap();
    session.commit_transaction().await.unwrap();
    let diagnostic = fixture::retained_failure("close_process", "runtime_unavailable");
    let adoption = AgentLogPublicationIdentity {
        key: "retry-adoption".into(),
        fingerprint: [7; 32],
        appended_at: MINUTE.into(),
    };
    // Adopt the log with a fixture diagnostic at the segmented tail.
    let marker = f
        .store
        .append_agent_log_keyed(&f.agent.id, &adoption, diagnostic.clone())
        .await
        .unwrap();
    assert_eq!(marker.kind, diagnostic);
    f.agent = f.store.get_agent(&f.agent.id).await.unwrap().unwrap();
    assert_eq!(f.agent.conversation.last_seq, marker.seq);
    let first = proposal(&f.agent, &marker, MINUTE, TWO_MINUTES);
    f.store
        .commit_agent_work_repeated_failure(first.clone(), None)
        .await
        .unwrap();
    assert_eq!(
        f.store.get_agent(&f.agent.id).await.unwrap(),
        Some(first.mutation.agent)
    );
    f.agent = claim(&f.store, &f.agent.id, TWO_MINUTES).await;
    assert_eq!(f.row().await.get_i64("document_schema_version").unwrap(), 2);
    assert_eq!(f.agent.conversation.last_seq, marker.seq);
    let retry = proposal(&f.agent, &marker, TWO_MINUTES, "2026-09-05T00:03:00Z");
    f.store
        .commit_agent_work_repeated_failure(retry.clone(), None)
        .await
        .unwrap();
    let expected = retry.mutation.agent.clone();
    let peer = MongoSandboxStore::open(&f.client, &f.name).await.unwrap();
    assert!(f
        .store
        .commit_agent_work_repeated_failure(retry, None)
        .await
        .is_err());
    assert_eq!(peer.get_agent(&f.agent.id).await.unwrap(), Some(expected));
    assert_eq!(
        peer.agent_log(&f.agent.id, marker.seq - 1, 2)
            .await
            .unwrap(),
        vec![marker.clone()]
    );
    assert_eq!(
        peer.append_agent_log_keyed(&f.agent.id, &adoption, diagnostic)
            .await
            .unwrap(),
        marker
    );
    f.cleanup().await;
}
