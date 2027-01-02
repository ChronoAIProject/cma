use cma_core_store::notice_publication::AgentNoticeBefore;
use cma_notifications::{rules::notification_schema, store::notification_indexes};
use layer2_core::{
    account_deletion::subject_hash,
    sandbox::{AgentLogEntry, AgentLogKind, AgentStatus, SandboxStatus},
    SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    Client,
};

use super::{NoticePublication, NoticePublicationSink, Publisher};
use crate::store::{
    account_deletions::{MongoAccountDeletionStore, RECORDS},
    agent_access_fixtures::sandbox,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn publisher_uses_the_exact_owner_and_cause_transaction() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "notice_publisher_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let admissions = db.collection::<Document>("sandbox_admissions");
    let items = db.collection::<Document>(notification_schema().items);

    assert_eq!(
        Publisher::open(&db).await.err().as_deref(),
        Some("automatic notifications require the notification schema")
    );
    for (name, indexes) in notification_indexes() {
        db.create_collection(name).await.unwrap();
        if !indexes.is_empty() {
            db.collection::<Document>(name)
                .create_indexes(indexes)
                .await
                .unwrap();
        }
    }
    MongoAccountDeletionStore::open(&db).await.unwrap();
    let publisher = Publisher::open(&db).await.unwrap();

    let mut before = sandbox("notification");
    before.status = SandboxStatus::Pausing;
    let mut after = before.clone();
    after.status = SandboxStatus::Paused;
    let mut foreign = after.clone();
    foreign.owner = SubjectId::new("another-owner");
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    publisher
        .stage(
            &mut session,
            NoticePublication::SandboxPause {
                before: &before,
                after: &foreign,
                operation: "pause-operation",
                retained_origin: Some("inactivity"),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        items
            .count_documents(doc! {})
            .session(&mut session)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        admissions
            .count_documents(doc! {})
            .session(&mut session)
            .await
            .unwrap(),
        0
    );
    session.abort_transaction().await.unwrap();

    let key = doc! {
        "_id": {
            "kind": "sandbox_paused",
            "object": after.id.as_str(),
            "cause": "pause-operation",
        },
    };
    for commit in [false, true] {
        session.start_transaction().await.unwrap();
        publisher
            .stage(
                &mut session,
                NoticePublication::SandboxPause {
                    before: &before,
                    after: &after,
                    operation: "pause-operation",
                    retained_origin: Some("inactivity"),
                },
            )
            .await
            .unwrap();
        let staged = items
            .find_one(key.clone())
            .session(&mut session)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(staged.get_str("recipient").unwrap(), after.owner.as_str());
        assert_eq!(staged.get_i64("personal_number").unwrap(), 1);
        assert!(admissions
            .find_one(doc! { "_id": after.owner.as_str() })
            .session(&mut session)
            .await
            .unwrap()
            .is_some());
        assert!(items.find_one(key.clone()).await.unwrap().is_none());
        if commit {
            session.commit_transaction().await.unwrap();
            assert_eq!(items.find_one(key.clone()).await.unwrap(), Some(staged));
        } else {
            session.abort_transaction().await.unwrap();
            assert!(items.find_one(key.clone()).await.unwrap().is_none());
            assert_eq!(admissions.count_documents(doc! {}).await.unwrap(), 0);
        }
    }
    db.collection::<Document>(RECORDS)
        .insert_one(doc! {
            "subject_hash": subject_hash(&after.owner),
            "status": "pending",
        })
        .await
        .unwrap();
    session.start_transaction().await.unwrap();
    publisher
        .stage(
            &mut session,
            NoticePublication::SandboxPause {
                before: &before,
                after: &after,
                operation: "pause-during-erasure",
                retained_origin: Some("inactivity"),
            },
        )
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    assert_eq!(items.count_documents(doc! {}).await.unwrap(), 1);

    let agent_owner = SubjectId::new("approval-owner");
    let agent = crate::auth::test_resources::agent(
        "approval-agent",
        "worktree",
        "workspace",
        "sandbox",
        agent_owner.as_str(),
        AgentStatus::WaitingApproval,
    );
    let entry = |seq, kind| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: "2026-01-01T00:00:00Z".into(),
        kind,
    };
    let request = |seq, id: &str| {
        entry(
            seq,
            AgentLogKind::ApprovalRequested {
                approval_id: id.into(),
                action: None,
                detail: None,
                runtime_locator: None,
            },
        )
    };
    let new_entries = [
        request(1, "reset"),
        entry(2, AgentLogKind::TurnCompleted { turn_sequence: 1 }),
        request(3, "z"),
        request(4, "done"),
        request(5, "a"),
        request(6, "z"),
        entry(
            7,
            AgentLogKind::ApprovalResolved {
                approval_id: "done".into(),
                decision: "approved".into(),
            },
        ),
        request(8, "b"),
    ];
    session.start_transaction().await.unwrap();
    publisher
        .stage(
            &mut session,
            NoticePublication::AgentLogs {
                before: AgentNoticeBefore {
                    id: agent.id.clone(),
                    owner: agent.owner.clone(),
                    status: agent.status,
                },
                after: &agent,
                new_entries: &new_entries,
            },
        )
        .await
        .unwrap();
    for (request, ordinal) in [
        ("a", Some(1)),
        ("b", Some(2)),
        ("z", Some(3)),
        ("reset", None),
        ("done", None),
    ] {
        let key = doc! { "_id": { "kind": "agent_approval_needed", "object": agent.id.as_str(), "cause": request } };
        let actual = items
            .find_one(key)
            .session(&mut session)
            .await
            .unwrap()
            .map(|item| {
                assert_eq!(item.get_str("recipient").unwrap(), agent_owner.as_str());
                item.get_i64("personal_number").unwrap()
            });
        assert_eq!(actual, ordinal);
    }
    session.abort_transaction().await.unwrap();

    db.drop().await.unwrap();
}
