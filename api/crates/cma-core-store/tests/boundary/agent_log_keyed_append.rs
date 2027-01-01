use super::{
    agent_log_events::assert_names, agent_log_keyed_publication::admission_of,
    agent_log_legacy_proof::agent_at, agent_log_refusals::assert_refusals,
    agent_log_segment_readback::published,
};
use cma_core_store::{
    agent_log_segments::{
        event_views::turn_start,
        keyed::{claim::stored_fence, domain, rules::*, settlement::recorded},
        publication::Publication,
        writer_reconcile::Outcome,
        TransactionLogError,
    },
    agent_log_storage::{append_readback::rules::*, publication_admission::rules::AdmissionKind},
};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, AgentLogEntry, AgentLogKind},
};
use mongodb::bson::{doc, Bson};

fn entry(seq: u64, content: &str) -> AgentLogEntry {
    AgentLogEntry {
        agent_id: AgentId("agt_fixture".into()),
        seq,
        appended_at: "at".into(),
        kind: AgentLogKind::AgentMessage {
            content: content.into(),
        },
    }
}

#[test]
fn the_latest_turn_is_the_position_of_its_start() {
    assert!(turn_start_valid(4, 4) && !turn_start_valid(3, 4) && !turn_start_valid(5, 4));
    let start_at = |seq| {
        move |kind: &AgentLogKind| {
            let entry = AgentLogEntry {
                kind: kind.clone(),
                ..entry(seq, "")
            };
            match turn_start(&entry) {
                Some(start) => turn_start_valid(start.sequence, entry.seq).to_string(),
                None => "none".into(),
            }
        }
    };
    assert_names(start_at(11), &[("TurnStarted", "true")], "none");
    assert_names(start_at(12), &[("TurnStarted", "false")], "none");
}

#[test]
fn an_append_is_found_only_as_its_exact_entry() {
    assert!(append_is_stored(4, 4) && append_is_stored(5, 4) && !append_is_stored(3, 4));
    let expected = entry(4, "own");
    let step = |stored: &AgentLogEntry| {
        append_step(
            (stored.seq, expected.seq),
            (stored, &expected),
            <AgentLogEntry as PartialEq>::eq,
        )
    };
    assert_eq!(step(&entry(4, "own")), AppendStep::Found);
    assert_eq!(step(&entry(4, "other")), AppendStep::Changed);
    assert_eq!(step(&entry(3, "own")), AppendStep::Other);
}

#[test]
fn a_stored_fence_is_absent_signed_or_other() {
    assert_eq!(stored_fence(None), StoredFence::Absent);
    for value in [i64::MIN, -1, 0, 1, i64::MAX] {
        assert_eq!(
            stored_fence(Some(&Bson::Int64(value))),
            StoredFence::Int64(value)
        );
    }
    for (kind, value) in super::bson_values::every_value() {
        let expected = match kind {
            "Int64" => StoredFence::Int64(3),
            _ => StoredFence::Other,
        };
        assert_eq!(stored_fence(Some(&value)), expected, "{kind}");
    }
}

#[test]
fn an_attempt_takes_the_next_fence() {
    assert!(attempt_clear::<()>(None) && !attempt_clear(Some(&())));
    let next = |stored: Option<Bson>| next_fence(stored_fence(stored.as_ref()));
    assert_eq!(next(None), Some(1));
    assert_eq!(next(Some(Bson::Int64(7))), Some(8));
    for refused in [
        Bson::Int64(0),
        Bson::Int64(-1),
        Bson::Int64(i64::MAX),
        Bson::Int32(7),
        Bson::Double(7.0),
        Bson::Null,
        Bson::String("7".into()),
        Bson::Document(doc! { "fence": 7_i64 }),
    ] {
        assert_eq!(next(Some(refused.clone())), None, "{refused:?}");
    }
}

#[tokio::test]
async fn a_source_names_the_admission_that_it_needs() {
    use AdmissionKind::{Activation, Rollover};
    assert_eq!(admission_kind(None), Some(Activation));
    assert_eq!(admission_kind(Some(true)), Some(Rollover));
    assert_eq!(admission_kind(Some(false)), None);
    // The log of one row is activated once. After that it has room for the next one.
    assert_eq!(admission_of(false).await, (Some(Activation), 2));
    assert_eq!(admission_of(true).await, (None, 2));
}

#[test]
fn only_a_permit_is_staged() {
    use AdmissionKind::{Activation, CapacityRecovery, Rollover};
    assert!(checks_index(Activation) && !checks_index(Rollover) && !checks_index(CapacityRecovery));
    for kind in [Activation, Rollover, CapacityRecovery] {
        assert_eq!(prepared_source(kind, Some(3)), PreparedSource::Stage(3));
    }
    assert_eq!(
        prepared_source::<()>(Rollover, None),
        PreparedSource::Segmented
    );
    assert_eq!(
        prepared_source::<()>(Activation, None),
        PreparedSource::Refused
    );
    assert_eq!(
        prepared_source::<()>(CapacityRecovery, None),
        PreparedSource::Refused
    );
}

#[test]
fn only_the_attempted_publication_settles() {
    let attempted = published(&agent_at(9)).1;
    let settled = |outcome: &Outcome| {
        settle(
            recorded(outcome),
            &attempted,
            <Publication as PartialEq>::eq,
        )
    };
    let own = Outcome::Recorded(Box::new(attempted.clone()));
    assert_eq!(recorded(&own), Some(&attempted));
    assert_eq!(settled(&own), Settlement::Settled);
    let mut other = attempted.clone();
    other.result_revision += 1;
    assert_eq!(
        settled(&Outcome::Recorded(Box::new(other))),
        Settlement::Changed
    );
    assert_eq!(settled(&Outcome::Unknown), Settlement::Unresolved);
}

#[test]
fn a_keyed_append_keeps_every_domain_refusal() {
    assert_refusals(
        |refusal| (domain(refusal.clone().into()).to_string() == refusal.to_string()).to_string(),
        &[],
        "true",
    );
    let hidden = domain(TransactionLogError::Driver(mongodb::error::Error::custom(
        "private",
    )));
    assert!(matches!(&hidden, SandboxStoreError::Unavailable(text) if !text.contains("private")));
}
