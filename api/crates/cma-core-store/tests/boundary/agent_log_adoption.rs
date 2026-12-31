use super::{
    agent_log_capture::Scope,
    agent_log_conversation::{answer, conversing, mutation, turn_completed},
    agent_log_legacy_proof::{agent_at, integrity, row, UnansweredStore},
};
use cma_core_store::agent_log_segments::{
    capture::CaptureScope as _,
    conversation::adoption::{preflight_error, rules::*, selected, settled_summary, PreflightWork},
    TransactionLogError,
};
use layer2_core::sandbox::store::SandboxStoreError;

/// A selected legacy log whose publication is valid.
const SELECTED: AdoptionFacts = AdoptionFacts {
    gate: true,
    segmented: Some(false),
    selected: true,
    named: false,
    valid: Some(true),
    pressed: None,
    admitted: None,
};

#[test]
fn a_stop_never_waits_for_an_adoption() {
    assert!(adoption_asked(true, false));
    assert!(!adoption_asked(true, true));
    assert!(!adoption_asked(false, false));
    assert!(!adoption_asked(false, true));
}

#[test]
fn a_log_is_adopted_only_for_a_reason() {
    use AdoptionStep::{Adopt, Keep, Measure, ReadAdmission, ReadAgent, Refuse, Validate};
    let other = AdoptionFacts {
        selected: false,
        ..SELECTED
    };
    for (facts, step) in [
        (
            AdoptionFacts {
                gate: false,
                ..SELECTED
            },
            Keep,
        ),
        (
            AdoptionFacts {
                segmented: None,
                ..SELECTED
            },
            ReadAgent,
        ),
        (
            AdoptionFacts {
                segmented: Some(true),
                ..SELECTED
            },
            Keep,
        ),
        (
            AdoptionFacts {
                valid: None,
                ..SELECTED
            },
            Validate,
        ),
        // A publication that is refused anyway is reported only for a selected log.
        (
            AdoptionFacts {
                valid: Some(false),
                ..SELECTED
            },
            Refuse,
        ),
        (
            AdoptionFacts {
                valid: Some(false),
                ..other
            },
            Keep,
        ),
        (SELECTED, Measure),
        (
            AdoptionFacts {
                named: true,
                ..SELECTED
            },
            Adopt,
        ),
        (
            AdoptionFacts {
                pressed: Some(true),
                ..SELECTED
            },
            Adopt,
        ),
        // Without pressure or a selection only an admitted operation is finished.
        (
            AdoptionFacts {
                pressed: Some(false),
                ..SELECTED
            },
            ReadAdmission,
        ),
        (other, ReadAdmission),
        (
            AdoptionFacts {
                admitted: Some(true),
                ..other
            },
            Adopt,
        ),
        (
            AdoptionFacts {
                admitted: Some(false),
                ..other
            },
            Keep,
        ),
        (
            AdoptionFacts {
                pressed: Some(false),
                admitted: Some(false),
                ..SELECTED
            },
            Keep,
        ),
    ] {
        assert_eq!(adoption_step(facts), step, "{facts:?}");
    }
}

#[test]
fn a_carried_checkpoint_describes_the_publication() {
    let fits = |same_agent, same_entries| {
        checkpoint_fits(Some(CarriedCheckpoint {
            same_agent,
            same_entries,
        }))
    };
    assert!(checkpoint_fits(None));
    assert!(fits(true, true));
    assert!(!fits(false, true));
    assert!(!fits(true, false));
    assert!(!fits(false, false));
}

#[test]
fn a_failed_preflight_names_no_driver_error() {
    let refused = preflight_error(SandboxStoreError::SequenceConflict.into());
    assert!(matches!(refused, SandboxStoreError::SequenceConflict));
    let driver = mongodb::error::Error::custom("host and port of the server");
    let SandboxStoreError::Unavailable(message) =
        preflight_error(TransactionLogError::Driver(driver))
    else {
        panic!("a driver error is an unavailable preflight");
    };
    assert_eq!(message, "Agent log adoption preflight is unavailable");
}

#[tokio::test]
async fn a_settlement_needs_the_trusted_summary() {
    let store = UnansweredStore::new(true).await;
    let mut scope = Scope::without_row(&store).await;
    let agent = agent_at(4);
    for (row, expected) in [
        // No summary, or one of an earlier head, authorizes no scan of the log.
        (row(4, None), "conflict"),
        (row(4, Some(integrity(&agent, 3, true))), "conflict"),
        // The present summary is read, and this server does not answer.
        (row(4, Some(integrity(&agent, 4, true))), "driver"),
    ] {
        let summary = settled_summary(&store, &agent, &row, scope.session()).await;
        assert_eq!(answer(summary), expected);
    }
}

#[tokio::test]
async fn an_adoption_asks_the_gate_before_the_agent() {
    let store = UnansweredStore::new(true).await;
    // An absent Agent would be reported, but the unanswered gate comes first.
    let mut scope = Scope::without_row(&store).await;
    let change = mutation(conversing(5), vec![turn_completed()]);
    let work = PreflightWork {
        sequence_interrupt: |_, _, _| unreachable!("the gate comes first"),
        validate_mutation: |_, _, _| unreachable!("the gate comes first"),
        require_owner: |_, _, _| unreachable!("the gate comes first"),
        validate_preconditions: |_, _, _, _| unreachable!("the gate comes first"),
        bind_domain: |_, _, _, _, _, _| unreachable!("the gate comes first"),
    };
    let result = selected(&store, &change, None, &work, &mut scope).await;
    assert_eq!(answer(result), "driver");
    assert!(store.effects().is_empty());
}
