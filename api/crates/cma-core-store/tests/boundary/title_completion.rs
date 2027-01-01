use std::time::{Duration, SystemTime};

use cma_core_store::{
    agent_title_state::{
        mutation::{
            rules::{Effect, Source},
            CompletionProof, TitleMutation, TitleOutcome,
        },
        read_title_state, TitleState,
    },
    agent_titles::{
        completion::{rules::*, *},
        write_errors::ApplyError,
    },
    sandbox_storage::agent_records::agent_document,
};
use layer2_core::sandbox::{
    Agent, AgentStatus, AgentTitle, AgentTitleClaim, AgentTitleClaimMode, AgentTitleClaimRequest,
    AgentTitleSource, AgentTitleStoreError, SetAgentTitleOutcome,
};
use mongodb::bson::{doc, Document};

use super::retained_decisions::agent;

const SET_AT: &str = "2026-09-05T01:00:00Z";

fn claim(holder: &str) -> AgentTitleClaim {
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    AgentTitleClaim::acquired(
        AgentTitleClaimRequest::new(agent().id, holder),
        AgentTitleClaimMode::Generate,
        start,
        start + Duration::from_secs(45),
    )
}

/// Each claim has its own token, so a test that compares claims keeps the one it made.
fn automatic() -> TitleMutation {
    automatic_with(claim("worker"))
}

fn automatic_with(claim: AgentTitleClaim) -> TitleMutation {
    TitleMutation::Automatic {
        claim,
        title: AgentTitle::new("A title").unwrap(),
        source: AgentTitleSource::Generated,
        set_at: SET_AT.into(),
    }
}

fn chosen() -> TitleMutation {
    TitleMutation::User {
        id: agent().id,
        title: AgentTitle::new("A title").unwrap(),
        set_at: SET_AT.into(),
        operation_token: "token".into(),
    }
}

fn current(agent: Agent) -> CurrentTitle {
    let row = agent_document(&agent).unwrap();
    let state = read_title_state(&row, &agent).unwrap();
    CurrentTitle { row, agent, state }
}

/// The row after the change is written: the claim has recorded its attempt before.
fn written(before: &CurrentTitle, change: &TitleChange) -> TitleState {
    let mut row = before.row.clone();
    row.insert("title_attempted", true);
    row.extend(change.fields.clone());
    read_title_state(&row, &change.next).unwrap()
}

#[test]
fn a_title_request_needs_its_own_source_and_a_time() {
    use TitleRequestRefusal::{NoTime, UserSource};
    for (source, timed, expected) in [
        (Some(Source::Generated), true, None),
        (Some(Source::Fallback), true, None),
        (None, true, None),
        (Some(Source::User), true, Some(UserSource)),
        (Some(Source::User), false, Some(UserSource)),
        (Some(Source::Generated), false, Some(NoTime)),
        (Some(Source::Fallback), false, Some(NoTime)),
        (None, false, Some(NoTime)),
    ] {
        assert_eq!(title_request_refusal(source, timed), expected);
    }
}

#[test]
fn only_an_automatic_title_has_a_claim() {
    let own = claim("worker");
    assert_eq!(
        title_automatic_claim(&automatic_with(own.clone())),
        Some(&own)
    );
    assert_eq!(title_automatic_claim(&chosen()), None);
}

#[test]
fn a_title_without_its_agent_does_not_complete() {
    let missing = |mutation| -> Option<TitleOutcome> { title_without_agent(&mutation) };
    assert!(matches!(
        missing(automatic()),
        Some(TitleOutcome::Automatic(false))
    ));
    assert!(missing(chosen()).is_none());
}

#[test]
fn a_deleted_agent_with_retained_effects_takes_no_automatic_title() {
    let effects = [
        (Effect::Legacy, false),
        (Effect::Ready, true),
        (Effect::Unresolved, true),
        (Effect::Accepted("A title"), true),
    ];
    for status in [
        AgentStatus::Starting,
        AgentStatus::Ready,
        AgentStatus::Working,
        AgentStatus::WaitingApproval,
        AgentStatus::Paused,
        AgentStatus::Stopping,
        AgentStatus::Stopped,
        AgentStatus::Restarting,
        AgentStatus::Deleting,
        AgentStatus::Failed,
        AgentStatus::Deleted,
    ] {
        for (effect, retained) in effects {
            let ended = status == AgentStatus::Deleted && retained;
            assert_eq!(title_publication_ended(&automatic(), status, effect), ended);
            assert!(!title_publication_ended(&chosen(), status, effect));
        }
    }
}

#[test]
fn each_kind_of_title_reports_only_its_own_answer() {
    use SetAgentTitleOutcome::{AlreadySet, Set};
    assert!(title_completed(TitleOutcome::Automatic(true)));
    assert!(!title_completed(TitleOutcome::Automatic(false)));
    assert!(!title_completed(TitleOutcome::User(Set)));
    assert_eq!(title_chosen(TitleOutcome::User(Set)), Some(Set));
    assert_eq!(
        title_chosen(TitleOutcome::User(AlreadySet)),
        Some(AlreadySet)
    );
    assert_eq!(title_chosen(TitleOutcome::Automatic(true)), None);
}

#[test]
fn a_title_stands_with_its_exact_claim_or_token() {
    let token = |stored| CompletionMark::Token {
        stored,
        written: "token",
    };
    for (mark, expected) in [
        (CompletionMark::Claim { completed: true }, true),
        (CompletionMark::Claim { completed: false }, false),
        (token(Some("token")), true),
        (token(Some("other")), false),
        (token(None), false),
    ] {
        assert_eq!(title_state_stands(true, mark), expected);
        assert!(!title_state_stands(false, mark));
    }
}

#[test]
fn another_row_at_the_sequence_is_a_conflict() {
    assert_eq!(title_entry_read(Some(true)), TitleEntryRead::Written);
    assert_eq!(title_entry_read(Some(false)), TitleEntryRead::Other);
    assert_eq!(title_entry_read(None), TitleEntryRead::Missing);
}

#[test]
fn a_title_moves_the_agent_and_its_log_by_one() {
    for mutation in [automatic(), chosen()] {
        let current = current(agent());
        let change = prepare_title(&mutation, &current).ok().unwrap();
        assert_eq!(change.next.revision, current.agent.revision + 1);
        assert_eq!(
            change.next.conversation.last_seq,
            current.agent.conversation.last_seq + 1
        );
        assert_eq!(change.entry.seq, change.next.conversation.last_seq);
        assert_eq!(change.completion, mutation.completion_fields());
        for (field, value) in &change.completion {
            assert_eq!(change.fields.get(field), Some(value));
        }
        // The caller adds the sequence with the integrity of its log.
        assert!(!change.fields.contains_key("last_seq"));
        assert_eq!(written(&current, &change).stored, Some(change.stored));
    }

    // No stored row holds this sequence, so only the read Agent has it.
    let mut last = current(agent());
    last.agent.conversation.last_seq = u64::MAX;
    assert!(matches!(
        prepare_title(&chosen(), &last),
        Err(ApplyError::Domain(AgentTitleStoreError::SequenceConflict))
    ));
}

#[test]
fn a_settled_title_needs_no_write() {
    assert!(settled_title(&chosen(), &current(agent())).is_none());
    let change = prepare_title(&chosen(), &current(agent())).ok().unwrap();
    let state = read_title_state(&change.fields, &change.next).unwrap();
    let titled = CurrentTitle {
        row: change.fields,
        agent: change.next,
        state,
    };
    assert!(matches!(
        settled_title(&chosen(), &titled),
        Some(TitleOutcome::User(SetAgentTitleOutcome::AlreadySet))
    ));
    assert!(matches!(
        settled_title(&automatic(), &titled),
        Some(TitleOutcome::Automatic(false))
    ));
}

#[test]
fn a_completion_mark_names_its_own_change() {
    let state = |mutation: &TitleMutation| {
        let current = current(agent());
        let change = prepare_title(mutation, &current).ok().unwrap();
        written(&current, &change)
    };
    let own = automatic();
    let completed = state(&own);
    let other = CompletionProof::Automatic(claim("other"));
    assert_eq!(
        completion_mark(&own.proof(), &completed),
        CompletionMark::Claim { completed: true }
    );
    assert_eq!(
        completion_mark(&other, &completed),
        CompletionMark::Claim { completed: false }
    );
    let user = CompletionProof::User("token".into());
    assert_eq!(
        completion_mark(&user, &state(&chosen())),
        CompletionMark::Token {
            stored: Some("token"),
            written: "token"
        }
    );
    assert_eq!(
        completion_mark(&user, &completed),
        CompletionMark::Token {
            stored: None,
            written: "token"
        }
    );
}

#[tokio::test]
async fn a_stored_log_row_is_a_changed_sequence() {
    for (code, conflict) in [(11_000, true), (112, false)] {
        let failed = doc! {"index": 0, "code": code, "errmsg": "fixture"};
        let reply = doc! {"ok": 1, "n": 0, "writeErrors": [failed]};
        let peer = super::mongo_peer::Peer::start([reply]).await;
        let error = peer
            .client
            .database("peer")
            .collection::<Document>("agent_log")
            .insert_one(doc! {"_id": "row"})
            .await
            .unwrap_err();
        match log_row_failure(error) {
            ApplyError::Domain(error) => {
                assert!(conflict);
                assert_eq!(error, AgentTitleStoreError::SequenceConflict);
            }
            ApplyError::Driver(_) => assert!(!conflict),
        }
    }
}
