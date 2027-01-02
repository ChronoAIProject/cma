use cma_operation_runner::fenced_timeout::provision_live_funding_rules::{
    provision_funding_jitter, provision_live_coverage, provision_live_funding,
    provision_live_funding_failure, LiveCoverageAction, LiveCoverageObservation, LiveFundingAction,
    LiveFundingAllocation, LiveFundingEntry, LiveFundingFailure, LiveFundingFailureAction,
    LiveFundingObservation, LiveFundingQuoteAnswer, LiveFundingSelection, LiveFundingWindow,
};

fn allocation(cpu_millis: u32, memory_mib: u32, disk_gib: u32) -> LiveFundingAllocation {
    LiveFundingAllocation {
        cpu_millis,
        memory_mib,
        disk_gib,
    }
}

fn funded() -> LiveFundingAllocation {
    allocation(10, 20, 30)
}

fn window(generation: u64, covered_until: u64) -> LiveFundingWindow {
    LiveFundingWindow {
        generation,
        covered_until,
        allocation: funded(),
    }
}

fn selection(
    generation: u64,
    current_generation: u64,
    unbilled_generation: Option<u64>,
    current: Option<LiveFundingWindow>,
    retained_count: usize,
    has_quote: bool,
    required: LiveFundingAllocation,
) -> LiveFundingSelection {
    LiveFundingSelection {
        generation,
        current_generation,
        unbilled_generation,
        current,
        retained_count,
        has_quote,
        required,
        now: 100,
    }
}

fn choose(selection: LiveFundingSelection) -> LiveFundingAction<u8, u8, u8> {
    provision_live_funding(LiveFundingObservation::Select(selection))
}

fn entry(
    owner: (&'static str, &'static str),
    sandbox: (&'static str, &'static str),
    unbilled_generation: Option<u64>,
    stopped: bool,
    retry_at: u64,
    has_last_error: bool,
    current_generation: u64,
) -> LiveFundingEntry<'static> {
    LiveFundingEntry {
        owner,
        sandbox,
        generation: 4,
        current_generation,
        unbilled_generation,
        stopped,
        retry_at,
        has_last_error,
        now: 100,
    }
}

fn admit(entry: LiveFundingEntry<'static>) -> LiveFundingAction<u8, u8, u8> {
    provision_live_funding(LiveFundingObservation::Entry(entry))
}

fn after_fund(
    unbilled_generation: Option<u64>,
    requested_generation: u64,
    current: Option<u8>,
) -> LiveCoverageAction<u8, u8, u8> {
    provision_live_coverage(LiveCoverageObservation::AfterFund {
        unbilled_generation,
        requested_generation,
        current,
    })
}

#[test]
fn live_selection_orders_preflight_generation_margin_and_exclusion() {
    assert!(matches!(
        provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Load(Ok(None))),
        LiveFundingAction::CreateState
    ));
    assert_eq!(
        provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Load(Ok(Some(9)))),
        LiveFundingAction::UseState(9)
    );
    assert_eq!(
        provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Load(Err(7))),
        LiveFundingAction::Refuse(7)
    );
    assert_ne!(
        provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Load(Err(7))),
        LiveFundingAction::Refuse(4)
    );

    let mismatch = ("owner", "other");
    let same = ("owner", "owner");
    let sandbox = ("sandbox", "sandbox");
    assert!(matches!(
        admit(entry(mismatch, sandbox, Some(4), true, 200, true, 4)),
        LiveFundingAction::RefuseIdentity
    ));
    assert!(matches!(
        admit(entry(
            same,
            ("sandbox", "other"),
            Some(4),
            true,
            200,
            true,
            4
        )),
        LiveFundingAction::RefuseIdentity
    ));
    assert!(matches!(
        admit(entry(same, sandbox, Some(4), true, 200, true, 4)),
        LiveFundingAction::ReturnUnbilled
    ));
    assert!(matches!(
        admit(entry(same, sandbox, Some(3), true, 200, true, 4)),
        LiveFundingAction::RefuseStopped
    ));
    assert!(matches!(
        admit(entry(same, sandbox, None, true, 200, true, 4)),
        LiveFundingAction::RefuseStopped
    ));
    assert!(matches!(
        admit(entry(same, sandbox, None, true, 50, false, 3)),
        LiveFundingAction::Fund
    ));
    assert!(matches!(
        admit(entry(same, sandbox, None, false, 100, true, 4)),
        LiveFundingAction::Fund
    ));
    assert!(matches!(
        admit(entry(same, sandbox, None, false, 200, false, 4)),
        LiveFundingAction::Fund
    ));
    assert!(matches!(
        admit(entry(same, sandbox, None, false, 101, true, 4)),
        LiveFundingAction::RetryScheduled
    ));

    assert!(matches!(
        provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Pending(true)),
        LiveFundingAction::RecoverPending
    ));
    assert!(matches!(
        provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Pending(false)),
        LiveFundingAction::ReadGeneration
    ));

    assert_eq!(
        choose(selection(4, u64::MAX, Some(3), None, 0, false, funded())),
        LiveFundingAction::StartUnbilledGeneration(4)
    );
    assert!(matches!(
        choose(selection(0, u64::MAX, None, None, 0, false, funded())),
        LiveFundingAction::GenerationOverflow
    ));
    assert!(matches!(
        choose(selection(6, 4, None, None, 0, false, funded())),
        LiveFundingAction::WrongGeneration
    ));
    assert_eq!(
        choose(selection(5, 4, None, None, 0, false, funded())),
        LiveFundingAction::StartReplacementGeneration(5)
    );
    assert!(matches!(
        choose(selection(5, 4, None, None, 1, false, funded())),
        LiveFundingAction::PriorCoverage
    ));
    assert!(matches!(
        choose(selection(
            5,
            4,
            None,
            Some(window(9, 101)),
            0,
            false,
            funded()
        )),
        LiveFundingAction::PriorCoverage
    ));
    assert_eq!(
        choose(selection(
            5,
            4,
            None,
            Some(window(9, 100)),
            0,
            false,
            funded()
        )),
        LiveFundingAction::StartReplacementGeneration(5)
    );

    let larger = allocation(11, 20, 30);
    assert!(matches!(
        choose(selection(4, 4, None, Some(window(4, 50)), 0, true, larger)),
        LiveFundingAction::InsufficientAllocation
    ));
    assert!(matches!(
        choose(selection(
            4,
            4,
            None,
            Some(window(4, 100)),
            0,
            true,
            funded()
        )),
        LiveFundingAction::ExpiredCoverage
    ));
    assert!(matches!(
        choose(selection(
            4,
            4,
            None,
            Some(window(4, 130)),
            0,
            true,
            funded()
        )),
        LiveFundingAction::CommitPending
    ));
    assert!(matches!(
        choose(selection(
            4,
            4,
            None,
            Some(window(4, 131)),
            32,
            true,
            funded()
        )),
        LiveFundingAction::Funded
    ));
    assert!(matches!(
        choose(selection(
            4,
            4,
            None,
            Some(window(4, 130)),
            32,
            true,
            funded()
        )),
        LiveFundingAction::EvidenceBacklog
    ));
    assert!(matches!(
        choose(selection(
            4,
            4,
            None,
            Some(window(4, 130)),
            31,
            true,
            funded()
        )),
        LiveFundingAction::CommitPending
    ));
    assert!(matches!(
        choose(selection(
            4,
            4,
            None,
            Some(window(4, 130)),
            0,
            false,
            funded()
        )),
        LiveFundingAction::GetQuote
    ));
    assert!(matches!(
        choose(selection(4, 4, None, None, 0, true, funded())),
        LiveFundingAction::GetQuote
    ));
    assert!(matches!(
        choose(selection(
            4,
            4,
            None,
            Some(window(3, 1000)),
            0,
            true,
            funded()
        )),
        LiveFundingAction::CommitPending
    ));

    assert_eq!(
        provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Quote {
            reply: LiveFundingQuoteAnswer::Offered(9),
            current: true,
            pending: true,
            retained: 4,
        }),
        LiveFundingAction::CheckQuote(9)
    );
    assert!(matches!(
        provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Quote {
            reply: LiveFundingQuoteAnswer::Refused {
                error: 7,
                not_enrolled: true,
            },
            current: false,
            pending: false,
            retained: 0,
        }),
        LiveFundingAction::SaveExclusion
    ));
    for (current, pending, retained, not_enrolled) in [
        (true, false, 0, true),
        (false, true, 0, true),
        (false, false, 1, true),
        (false, false, 0, false),
    ] {
        assert_eq!(
            provision_live_funding::<u8, u8, u8>(LiveFundingObservation::Quote {
                reply: LiveFundingQuoteAnswer::Refused {
                    error: 7,
                    not_enrolled,
                },
                current,
                pending,
                retained,
            }),
            LiveFundingAction::Refuse(7)
        );
    }
}

#[test]
fn post_fund_keeps_the_original_failure_then_the_retained_window() {
    assert_eq!(
        provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Funded(Err(7))),
        LiveCoverageAction::RecordFailure(7)
    );
    assert_ne!(
        provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Funded(Err(7))),
        LiveCoverageAction::RecordFailure(4)
    );
    assert_eq!(
        provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Funded(Ok(()))),
        LiveCoverageAction::ReadWindow
    );
    assert_eq!(
        after_fund(Some(4), 4, Some(9)),
        LiveCoverageAction::ReturnUnbilled
    );
    assert_eq!(
        after_fund(Some(3), 4, Some(9)),
        LiveCoverageAction::SampleClock(9)
    );
    assert_ne!(
        after_fund(None, 4, Some(9)),
        LiveCoverageAction::SampleClock(4)
    );
    assert_eq!(
        after_fund(None, 4, Some(9)),
        LiveCoverageAction::SampleClock(9)
    );
    assert_eq!(after_fund(None, 4, None), LiveCoverageAction::MissingWindow);
    assert_eq!(
        after_fund(Some(3), 4, None),
        LiveCoverageAction::MissingWindow
    );
    assert_eq!(
        provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Live {
            until: 700,
            bound: false,
            window: 9,
        }),
        LiveCoverageAction::ReturnCutoff(700)
    );
    assert_eq!(
        provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Live {
            until: 700,
            bound: true,
            window: 9,
        }),
        LiveCoverageAction::QualifyRuntime(700, 9)
    );
    assert_eq!(
        provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Runtime(700, Ok(Some(8)))),
        LiveCoverageAction::SetDeadline(700, 8)
    );
    assert_eq!(
        provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Runtime(700, Ok(None))),
        LiveCoverageAction::Conflict
    );
    assert_eq!(
        provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Runtime(700, Err(7))),
        LiveCoverageAction::Refuse(7)
    );
    assert_eq!(
        provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Deadline(700, Err(7))),
        LiveCoverageAction::Refuse(7)
    );
    assert_eq!(
        provision_live_coverage::<u8, u8, u8>(LiveCoverageObservation::Deadline(700, Ok(()))),
        LiveCoverageAction::ReturnCutoff(700)
    );
}

#[test]
fn funding_conflict_skips_and_other_failures_save_one_attempt() {
    let error = 7u8;
    assert_eq!(
        provision_live_funding_failure(LiveFundingFailure::<u8>::Conflict, 0, 3, 100),
        LiveFundingFailureAction::Skip
    );
    assert_eq!(
        provision_live_funding_failure(LiveFundingFailure::RateLimited(&error, 9), 0, 3, 100),
        LiveFundingFailureAction::Save {
            error: &error,
            attempts: 1,
            retry_at: 109
        }
    );
    assert_eq!(
        provision_live_funding_failure(LiveFundingFailure::Other(&error), 0, 3, 100),
        LiveFundingFailureAction::Save {
            error: &error,
            attempts: 1,
            retry_at: 105
        }
    );
    assert_eq!(
        provision_live_funding_failure(LiveFundingFailure::Other(&error), u32::MAX, 0, 100),
        LiveFundingFailureAction::Save {
            error: &error,
            attempts: u32::MAX,
            retry_at: 160
        }
    );
}

#[test]
fn funding_jitter_is_the_operation_bytes_mod_three() {
    assert_eq!(provision_funding_jitter(&[]), 0);
    assert_eq!(provision_funding_jitter(&[5]), 2);
    assert_eq!(provision_funding_jitter(&[1, 1]), 2);
}
