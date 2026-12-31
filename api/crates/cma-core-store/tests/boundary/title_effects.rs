use cma_core_store::{
    agent_title_state::{
        claim_fields,
        effect::{encode, initial_fields, legacy_unknown_fields, CUSTODY, FLOOR},
        mutation::rules::{Effect, Source},
        read_title_state,
    },
    agent_titles::{effects::rules::*, effects::*, rules::TitleFailure},
};
use layer2_core::{
    sandbox::{
        store::SandboxStoreError, Agent, AgentStatus, AgentTitle, AgentTitleClaim,
        AgentTitleClaimMode, AgentTitleClaimRequest, AgentTitleEffect, AgentTitleEffectIntent,
        AgentTitleEffectState, AgentTitleStoreError,
    },
    AgentId,
};
use mongodb::bson::{doc, Bson, DateTime, Document};
use std::time::{Duration, SystemTime};

use super::retained_decisions::agent;

fn claim(holder: &str) -> AgentTitleClaim {
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    AgentTitleClaim::acquired(
        AgentTitleClaimRequest::new(AgentId("agt_fixture".into()), holder),
        AgentTitleClaimMode::Generate,
        start,
        start + Duration::from_secs(45),
    )
}

fn intent(claim: &AgentTitleClaim) -> AgentTitleEffectIntent {
    AgentTitleEffectIntent {
        agent_id: claim.agent_id().clone(),
        nonce: "eefc7507-7992-4106-8d44-9cd9d390dc1f".into(),
        holder: claim.holder().into(),
        claim_token: claim.token().into(),
        acquired_ms: 1_000,
        expires_ms: 46_000,
        turn_sequence: 3,
        transcript_digest: "1".repeat(64),
        request_digest: "2".repeat(64),
        strategy: "fixture".into(),
    }
}

fn effect(claim: &AgentTitleClaim, result: Option<&str>) -> AgentTitleEffect {
    AgentTitleEffect {
        version: 1,
        intent: intent(claim),
        result: result.map(|title| AgentTitle::new(title).unwrap()),
    }
}

fn retained(claim: &AgentTitleClaim, result: Option<&str>) -> AgentTitleEffectState {
    AgentTitleEffectState::Retained(Box::new(effect(claim, result)))
}

#[test]
fn custody_shows_an_empty_effect_as_ready() {
    assert!(title_shown_ready(Effect::Legacy, true));
    assert!(!title_shown_ready(Effect::Legacy, false));
    for effect in [
        Effect::Ready,
        Effect::Unresolved,
        Effect::Accepted("A title"),
    ] {
        assert!(!title_shown_ready(effect, true));
    }
}

const OPEN: RetainedRequest = RetainedRequest::Retained {
    same: true,
    answered: false,
};
const ANSWERED: RetainedRequest = RetainedRequest::Retained {
    same: true,
    answered: true,
};
const FOREIGN: [RetainedRequest; 2] = [
    RetainedRequest::Retained {
        same: false,
        answered: false,
    },
    RetainedRequest::Retained {
        same: false,
        answered: true,
    },
];

#[test]
fn only_a_ready_agent_retains_a_request() {
    assert_eq!(title_begin(RetainedRequest::Ready), TitleBegin::Write);
    assert_eq!(title_begin(OPEN), TitleBegin::Confirm);
    for request in [RetainedRequest::Unknown, ANSWERED, FOREIGN[0], FOREIGN[1]] {
        assert_eq!(title_begin(request), TitleBegin::Refuse);
    }
}

#[test]
fn only_the_open_request_of_the_claim_is_sent() {
    assert!(title_request_open(OPEN, true));
    assert!(!title_request_open(OPEN, false));
    for request in [
        RetainedRequest::Unknown,
        RetainedRequest::Ready,
        ANSWERED,
        FOREIGN[0],
        FOREIGN[1],
    ] {
        assert!(!title_request_open(request, true));
    }
}

#[test]
fn the_first_answer_stays() {
    for same_answer in [false, true] {
        assert_eq!(title_accept(OPEN, same_answer), TitleAccept::Write);
        assert_eq!(
            title_accept(ANSWERED, same_answer),
            TitleAccept::Settled(same_answer)
        );
        for request in [
            RetainedRequest::Unknown,
            RetainedRequest::Ready,
            FOREIGN[0],
            FOREIGN[1],
        ] {
            assert_eq!(
                title_accept(request, same_answer),
                TitleAccept::Settled(false)
            );
        }
    }
}

#[test]
fn a_missing_row_is_not_found() {
    assert_eq!(title_effect_row(Some(7)), Ok(7));
    assert_eq!(title_effect_row::<u8>(None), Err(TitleFailure::NotFound));
}

#[test]
fn a_request_belongs_to_its_claim() {
    let owner = claim("worker");
    let exact = intent(&owner);
    checked_intent(&owner, &exact).unwrap();
    assert!(matches!(
        checked_intent(&claim("other"), &exact),
        Err(AgentTitleStoreError::InvalidClaim)
    ));
    let mut corrupt = exact;
    corrupt.turn_sequence = 0;
    for claim in [&owner, &claim("other")] {
        assert!(matches!(
            checked_intent(claim, &corrupt),
            Err(AgentTitleStoreError::Corrupt)
        ));
    }
}

#[test]
fn every_effect_state_names_its_request() {
    let owner = claim("worker");
    let other = intent(&claim("other"));
    for (state, same, foreign) in [
        (
            AgentTitleEffectState::Legacy,
            RetainedRequest::Unknown,
            RetainedRequest::Unknown,
        ),
        (
            AgentTitleEffectState::LegacyUnknown,
            RetainedRequest::Unknown,
            RetainedRequest::Unknown,
        ),
        (
            AgentTitleEffectState::Ready,
            RetainedRequest::Ready,
            RetainedRequest::Ready,
        ),
        (retained(&owner, None), OPEN, FOREIGN[0]),
        (retained(&owner, Some("A title")), ANSWERED, FOREIGN[1]),
    ] {
        assert_eq!(retained_request(&state, &intent(&owner)), same);
        assert_eq!(retained_request(&state, &other), foreign);
    }
}

#[test]
fn only_the_exact_effect_is_retained() {
    let owner = claim("worker");
    let written = effect(&owner, Some("A title"));
    assert!(retained_exactly(
        &retained(&owner, Some("A title")),
        &written
    ));
    for stored in [
        AgentTitleEffectState::Legacy,
        AgentTitleEffectState::Ready,
        AgentTitleEffectState::LegacyUnknown,
        retained(&owner, None),
        retained(&owner, Some("Another title")),
        retained(&claim("other"), Some("A title")),
    ] {
        assert!(!retained_exactly(&stored, &written));
    }
}

fn read_fixture(_: &Document) -> Result<Agent, SandboxStoreError> {
    Ok(agent())
}

fn read_deleted(_: &Document) -> Result<Agent, SandboxStoreError> {
    let mut agent = agent();
    agent.status = AgentStatus::Deleted;
    Ok(agent)
}

fn read_other(_: &Document) -> Result<Agent, SandboxStoreError> {
    let mut agent = agent();
    agent.id = AgentId("agt_other".into());
    Ok(agent)
}

#[test]
fn a_live_claim_matches_the_unchanged_agent() {
    let facts = ClaimedAgent {
        same_agent: true,
        deleted: false,
        stored: None,
        leased: true,
    };
    for (stored, live) in [
        (None, true),
        (Some(Source::Fallback), true),
        (Some(Source::Generated), false),
        (Some(Source::User), false),
    ] {
        assert_eq!(title_claim_live(ClaimedAgent { stored, ..facts }), live);
    }

    let owner = claim("worker");
    let mut row = claim_fields(&owner, false);
    row.extend(initial_fields());
    let filter = live_filter(&row, &owner, read_fixture).unwrap().unwrap();
    let mut expected = doc! {
        "channel_reuse_cleanup_execution": {"$exists": false},
        "_id": "agt_fixture",
        "document_schema_version": {"$in": [1_i64, 2_i64]},
        "revision": 5_i64,
        "last_seq": 0_i64,
        "record.conversation.last_seq": 0_i64,
        "title_lease_holder": "worker",
        "title_lease_token": owner.token(),
        "title_lease_mode": "generate",
        "title_lease_acquired_at": DateTime::from_millis(1_000),
        "title_lease_expires_at": DateTime::from_millis(46_000),
        "title": Bson::Null,
        "$expr": {"$lt": ["$$NOW", DateTime::from_millis(46_000)]},
    };
    expected.insert(FLOOR, 1_i32);
    assert_eq!(filter, expected);

    assert!(live_filter(&row, &claim("other"), read_fixture)
        .unwrap()
        .is_none());
    for read_agent in [read_deleted, read_other] {
        assert!(live_filter(&row, &owner, read_agent).unwrap().is_none());
    }
    assert!(matches!(
        live_filter(&claim_fields(&owner, false), &owner, read_fixture),
        Err(AgentTitleStoreError::Corrupt)
    ));
}

#[test]
fn a_retained_effect_fences_its_publication() {
    let owner = claim("worker");
    let mut custody = doc! {"_id": "agt_fixture", FLOOR: 2_i32};
    custody.insert(CUSTODY, encode(&effect(&owner, None)).unwrap());
    let predicate = doc! {"_id": "agt_fixture"};
    let fenced = doc! {"$and": [
        {"_id": "agt_fixture"},
        {"$expr": {"$lt": ["$$NOW", DateTime::from_millis(46_000)]}},
    ]};
    for (row, expected) in [
        (doc! {}, &predicate),
        (initial_fields(), &fenced),
        (legacy_unknown_fields(), &fenced),
        (custody, &fenced),
    ] {
        let state = read_title_state(&row, &agent()).unwrap_or_else(|_| panic!("a title state"));
        let mut filter = predicate.clone();
        publication_filter(&mut filter, &owner, &state);
        assert_eq!(&filter, expected);
    }
}
