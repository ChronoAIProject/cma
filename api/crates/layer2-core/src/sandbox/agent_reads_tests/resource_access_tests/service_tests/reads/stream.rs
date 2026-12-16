use super::*;
use crate::resource_access::{AgentShareAudience, CreateAgentShareLink};
use crate::sandbox::{AgentEventStreamAuthorization, AgentVisibleLogEntry, RecordedToolOutput};

const ANSWER: &str = "First fixture answer";
const FOLLOW_UP: &str = "Second fixture answer";
const CONVERSATION: &str = "fixture-conversation";
const TURN: u64 = 3;
const TOOLS_AFTER: u64 = TURN + 1;

fn tool_records() -> Vec<AgentLogKind> {
    vec![
        AgentLogKind::ToolCallStarted {
            call_id: "fixture-call".into(),
            title: "fixture-tool-caption".into(),
            kind: "command".into(),
            status: "running".into(),
        },
        AgentLogKind::ToolCallUpdated {
            call_id: "fixture-call".into(),
            status: "failed".into(),
            title: Some("fixture-tool-result".into()),
            output: Some(RecordedToolOutput {
                text: "fixture-tool-inline".into(),
                truncated: true,
            }),
        },
        AgentLogKind::ToolOutputReported {
            call_id: "fixture-call".into(),
            output: RecordedToolOutput {
                text: "fixture-tool-chunk".into(),
                truncated: false,
            },
        },
        AgentLogKind::ToolExitCodeReported {
            call_id: "fixture-call".into(),
            exit_code: 7,
        },
    ]
}

async fn projection_history(store: &InMemorySandboxStore) -> Agent {
    let agent = store
        .get_agent(&AgentId("agent".into()))
        .await
        .unwrap()
        .unwrap();
    let mut kinds = vec![
        AgentLogKind::ConversationOpened {
            conversation_id: CONVERSATION.into(),
            runtime_generation: 7,
        },
        AgentLogKind::TurnStarted {
            turn_sequence: TURN,
            model: None,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "First fixture request".into(),
        },
    ];
    kinds.extend(tool_records());
    kinds.extend([
        AgentLogKind::AgentMessage {
            content: ANSWER.into(),
        },
        AgentLogKind::ApprovalRequested {
            approval_id: "fixture-approval".into(),
            action: Some("fixture-action".into()),
            detail: None,
            runtime_locator: None,
        },
        AgentLogKind::TurnCompleted {
            turn_sequence: TURN,
        },
    ]);
    replace_history(store, agent, kinds, Some(CONVERSATION), Some(7), None).await
}

async fn recipient_stream(
    reads: &AgentReadService,
    access: &ResourceAccessService,
    id: &AgentId,
    mode: ShareMode,
) -> AgentEventStreamAuthorization {
    let link_value = "0".repeat(64);
    let share = access
        .create_agent_share_link(
            &context("owner"),
            None,
            CreateAgentShareLink {
                agent_id: id.clone(),
                mode,
                audience: AgentShareAudience::Public,
                token: link_value.clone(),
                idempotency_key: "grant".into(),
            },
        )
        .await
        .unwrap()
        .share;
    access
        .redeem_agent_share_link(&context("recipient"), None, &share.id, &link_value)
        .await
        .unwrap();
    reads
        .authorize_event_stream(&context("recipient"), None, id)
        .await
        .unwrap()
}

fn encoded(values: &impl serde::Serialize) -> String {
    serde_json::to_string(values).unwrap()
}

#[tokio::test]
async fn history_pages_and_stream_windows_preserve_positions_by_view() {
    for mode in [ShareMode::View, ShareMode::ViewWrite] {
        let (store, _, access, _) = setup(Reply::Role(OrganizationRole::Viewer)).await;
        let agent = projection_history(&store).await;
        let reads = service(store.clone()).with_resource_access(Arc::new(access.clone()));
        let shared = recipient_stream(&reads, &access, &agent.id, mode).await;
        let snapshot = reads.event_stream_snapshot(&shared).await.unwrap();
        assert_eq!(snapshot.head, agent.conversation.last_seq);
        assert_eq!(
            snapshot
                .history
                .iter()
                .filter(|row| row.kind
                    == Some(AgentLogKind::AgentMessage {
                        content: ANSWER.into(),
                    }))
                .count(),
            1
        );
        assert!(!encoded(&snapshot.history).contains("fixture-tool-"));
        assert_eq!(
            encoded(&snapshot.history).matches("turn_completed").count(),
            1
        );
        let count = tool_records().len() as u16;
        let (page, cursor) = reads
            .log_page_authorized(&context("recipient"), None, &agent.id, TOOLS_AFTER, count)
            .await
            .unwrap();
        assert_eq!(page.len(), usize::from(count));
        assert!(page.iter().all(|row| row.kind.is_none()));
        assert!(!encoded(&page).contains("fixture-tool-"));
        for (offset, row) in page.iter().enumerate() {
            assert_eq!(row.seq, TOOLS_AFTER + 1 + offset as u64);
            assert_eq!(row.appended_at, NOW);
        }
        let after = page.last().unwrap().seq;
        assert_eq!(cursor, Some(after));
        let window = reads
            .event_stream_window(&shared, after, Some(snapshot.head), 10)
            .await
            .unwrap();
        assert_eq!(window.entries[0].sequence, after + 1);
        let events: Vec<_> = window.entries.iter().map(|row| &row.kind).collect();
        assert_eq!(encoded(&events).matches(ANSWER).count(), 1);
        assert_eq!(encoded(&events).matches("turn_completed").count(), 1);
        let withheld = reads
            .event_stream_window(&shared, TOOLS_AFTER, Some(snapshot.head), count)
            .await
            .unwrap();
        assert_eq!(withheld.entries.len(), usize::from(count));
        assert!(withheld.entries.iter().all(|row| row.kind.is_none()));
        assert_eq!(withheld.entries.last().unwrap().sequence, after);

        let turn_sequence = snapshot.head + 1;
        let additions = [
            AgentLogKind::TurnStarted {
                turn_sequence,
                model: None,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "Second fixture request".into(),
            },
            tool_records().remove(0),
            AgentLogKind::AgentMessage {
                content: FOLLOW_UP.into(),
            },
            AgentLogKind::TurnCompleted { turn_sequence },
        ];
        let mut current = agent.clone();
        current.revision += 1;
        current.conversation.last_seq += additions.len() as u64;
        store.save_agent(agent.revision, current).await.unwrap();
        for kind in additions {
            store
                .append_agent_log(&agent.id, NOW.into(), kind)
                .await
                .unwrap();
        }
        let reconnected = reads
            .authorize_event_stream(&context("recipient"), None, &agent.id)
            .await
            .unwrap();
        for held in [&shared, &reconnected] {
            let tail = reads
                .event_stream_window(held, snapshot.head, None, 10)
                .await
                .unwrap();
            assert_eq!(tail.entries.len(), 5);
            assert!(tail.entries[2].kind.is_none());
            assert_eq!(tail.entries[2].sequence, turn_sequence + 2);
            assert_eq!(encoded(&tail.entries[3].kind).matches(FOLLOW_UP).count(), 1);
            assert!(reads
                .event_stream_window(held, tail.through, None, 10)
                .await
                .unwrap()
                .entries
                .is_empty());
        }
    }
}

#[tokio::test]
async fn personal_history_preserves_records_and_separate_views() {
    let (store, _, access, _) = setup(Reply::Role(OrganizationRole::Viewer)).await;
    let agent = projection_history(&store).await;
    let reads = service(store.clone()).with_resource_access(Arc::new(access.clone()));
    let stored = store.agent_log(&agent.id, 0, 200).await.unwrap();
    let expected: Vec<_> = stored
        .iter()
        .map(|entry| AgentVisibleLogEntry::from_entry(entry.clone(), true))
        .collect();
    let owner = reads
        .authorize_event_stream(&context("owner"), None, &agent.id)
        .await
        .unwrap();
    let shared = recipient_stream(&reads, &access, &agent.id, ShareMode::View).await;
    assert!(owner.can_review_external_approval());
    assert!(!shared.can_review_external_approval());
    let snapshot = reads.event_stream_snapshot(&owner).await.unwrap();
    assert_eq!(encoded(&snapshot.history), encoded(&expected));
    for (record, expected_kind) in snapshot
        .history
        .iter()
        .skip(TOOLS_AFTER as usize)
        .zip(tool_records())
    {
        assert_eq!(record.kind.as_ref(), Some(&expected_kind));
    }
    let page = reads
        .log_authorized(&context("owner"), None, &agent.id, 0, 200)
        .await
        .unwrap();
    assert_eq!(encoded(&page), encoded(&expected));
    let window = reads
        .event_stream_window(&owner, 0, None, 200)
        .await
        .unwrap();
    let entries: Vec<_> = window.entries.iter().map(|row| &row.kind).collect();
    assert!(encoded(&entries).contains("fixture-tool-inline"));
    let transcript = reads
        .transcript_authorized(&context("owner"), None, &agent.id)
        .await
        .unwrap();
    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(transcript.turns[0].final_answer().unwrap().content, ANSWER);
    assert!(!encoded(&transcript).contains("fixture-tool-"));
    let reload = reads.event_stream_snapshot(&shared).await.unwrap();
    assert!(!encoded(&reload.history).contains("fixture-tool-"));
    assert_eq!(store.agent_log(&agent.id, 0, 200).await.unwrap(), stored);
}

#[tokio::test]
async fn stream_projects_safe_history_and_revocation_preserves_independent_owner() {
    let (store, _, access, selector) = setup(Reply::Role(OrganizationRole::Viewer)).await;
    let agent = history(&store).await;
    let reads = service(store.clone()).with_resource_access(Arc::new(access.clone()));
    let owner = reads
        .authorize_event_stream(&context("owner"), None, &agent.id)
        .await
        .unwrap();
    let share = access
        .change_share(
            &context("owner"),
            Some("request-credential"),
            create(&selector, "grant"),
        )
        .await
        .unwrap()
        .share;
    let shared = reads
        .authorize_event_stream(&context("recipient"), Some("request-credential"), &agent.id)
        .await
        .unwrap();
    assert!(owner.revalidation_deadline().is_none());
    assert!(shared.revalidation_deadline().is_some());
    let snapshot = reads.event_stream_snapshot(&shared).await.unwrap();
    let original = store.agent_log(&agent.id, 0, 200).await.unwrap();
    assert_eq!(snapshot.id, agent.id);
    assert_eq!(snapshot.head, agent.conversation.last_seq);
    assert_eq!(snapshot.history.len(), original.len());
    for (visible, stored) in snapshot.history.iter().zip(&original) {
        assert_eq!(
            (visible.seq, &visible.appended_at),
            (stored.seq, &stored.appended_at)
        );
        assert!(!serde_json::to_string(&visible.kind)
            .unwrap()
            .contains("private-"));
    }
    assert!(snapshot.history[0].kind.is_none());
    access
        .change_share(&context("owner"), None, revoke(&selector, &share))
        .await
        .unwrap();
    assert!(matches!(
        reads.validate_event_stream(&shared).await,
        Err(AgentReadError::Access(ResourceAccessError::Store(
            ResourceAccessStoreError::Conflict
        )))
    ));
    let personal = reads.event_stream_snapshot(&owner).await.unwrap();
    assert_eq!(personal.history.len(), original.len());
    for (visible, stored) in personal.history.iter().zip(&original) {
        let mut expected = stored.kind.clone();
        if let AgentLogKind::TurnFailed { failure, .. } = &mut expected {
            *failure = crate::sandbox::public_agent_turn_failure(failure);
        }
        assert_eq!(visible.kind.as_ref(), Some(&expected));
    }
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
    assert_eq!(store.agent_log(&agent.id, 0, 200).await.unwrap(), original);
}

#[tokio::test]
async fn stream_lifetime_is_monotonic_and_cannot_renew_without_new_authority() {
    let (store, authority, access, selector) = setup(Reply::Role(OrganizationRole::Viewer)).await;
    let agent = history(&store).await;
    access
        .change_share(
            &context("owner"),
            Some("request-credential"),
            create(&selector, "grant"),
        )
        .await
        .unwrap();
    let reads = service(store).with_resource_access(Arc::new(access));
    let held = reads
        .authorize_event_stream(&context("recipient"), Some("request-credential"), &agent.id)
        .await
        .unwrap();
    let calls = authority.calls.load(Ordering::SeqCst);
    *authority.reply.lock().unwrap() = Reply::Missing;
    tokio::time::pause();
    tokio::time::advance(MAX_MEMBERSHIP_AGE).await;
    assert!(matches!(
        reads.validate_event_stream(&held).await,
        Err(AgentReadError::Access(ResourceAccessError::Access(
            AccessError::RevalidationRequired
        )))
    ));
    assert!(reads.event_stream_snapshot(&held).await.is_err());
    assert_eq!(
        authority.calls.load(Ordering::SeqCst),
        calls,
        "a held stream cannot refresh evidence"
    );
    tokio::time::resume();
    assert!(matches!(
        reads
            .authorize_event_stream(&context("recipient"), Some("request-credential"), &agent.id)
            .await,
        Err(AgentReadError::NotFound)
    ));
    *authority.reply.lock().unwrap() = Reply::Outage;
    assert!(matches!(
        reads
            .authorize_event_stream(&context("recipient"), Some("request-credential"), &agent.id)
            .await,
        Err(AgentReadError::Access(ResourceAccessError::Membership(
            MembershipError::Unavailable
        )))
    ));
    assert!(reads
        .authorize_event_stream(&context("owner"), None, &agent.id)
        .await
        .is_ok());
}
