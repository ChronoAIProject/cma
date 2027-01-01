use cma_core_store::sandbox_storage::inactivity_certification::rules::*;

#[test]
fn pending_evidence_survives_missing_until_a_byte_refusal() {
    assert_eq!(
        certification_action(Evidence::<u64>::Missing, Progress::Preparing),
        CertificationAction::Defer(Progress::Preparing)
    );
    assert_eq!(
        certification_action(Evidence::<u64>::Preparing, Progress::Missing),
        CertificationAction::Defer(Progress::Preparing)
    );
    assert_eq!(
        certification_action(Evidence::Latest(7), Progress::Missing),
        CertificationAction::Head(7)
    );
    assert_eq!(
        certification_action(Evidence::<u64>::ByteLimit, Progress::Missing),
        CertificationAction::ByteLimit
    );
    assert_eq!(
        certification_action(Evidence::<u64>::AggregateBytes, Progress::Preparing),
        CertificationAction::AggregateBytes
    );
}

#[test]
fn one_busy_agent_at_any_place_prevents_the_pause() {
    use Progress::{Complete, Missing, Preparing};
    assert_eq!(certification_progress(&[]), Complete);
    assert_eq!(certification_progress(&[Complete; 3]), Complete);
    for busy in [Missing, Preparing] {
        assert_eq!(certification_progress(&[busy]), busy);
        for place in 0..3 {
            let mut agents = [Complete; 3];
            agents[place] = busy;
            assert_eq!(certification_progress(&agents), busy, "{place}");
        }
    }
    assert_eq!(certification_progress(&[Missing, Preparing]), Preparing);
    assert_eq!(certification_progress(&[Preparing, Missing]), Preparing);
}

#[test]
fn selects_the_first_quiet_nonempty_legacy_agent() {
    let quiet = || QuietAgent {
        status: "ready",
        work_settled: true,
        worker_lease: false,
        stop_requested: false,
        active_turn: false,
        queued_messages: 0,
        head: 1,
    };
    assert!(next_certification_agent::<u64>(None, quiet()));
    assert!(!next_certification_agent(Some(&20), quiet()));
    assert!(!next_certification_agent::<u64>(
        None,
        QuietAgent { head: 0, ..quiet() }
    ));
    assert!(!next_certification_agent::<u64>(
        None,
        QuietAgent {
            queued_messages: 1,
            ..quiet()
        }
    ));
    assert!(!next_certification_agent::<u64>(
        None,
        QuietAgent {
            status: "working",
            ..quiet()
        }
    ));
    assert!(next_certification_agent::<u64>(
        None,
        QuietAgent {
            status: "paused",
            ..quiet()
        }
    ));
}

#[test]
fn completion_keeps_the_original_budget_reason() {
    assert_eq!(
        certification_completion(Progress::Complete, 7),
        Completion::Certified
    );
    assert_eq!(
        certification_completion(Progress::Preparing, 7),
        Completion::Pending
    );
    assert_eq!(
        certification_completion(Progress::Missing, 7),
        Completion::Missing(7)
    );
}

#[test]
fn preserves_the_original_preparation_labels() {
    assert_eq!(preparation_label(PreparationOutcome::Progress), "progress");
    assert_eq!(
        preparation_label(PreparationOutcome::Certified),
        "certified"
    );
    assert_eq!(
        preparation_label(PreparationOutcome::ByteLimit),
        "byte_limit"
    );
    assert_eq!(preparation_label(PreparationOutcome::Refused), "refused");
    assert_eq!(preparation_label(PreparationOutcome::Timeout), "timeout");
}
