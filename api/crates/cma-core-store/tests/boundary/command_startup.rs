use cma_core_store::agent_commands::startup::rules::{
    agent_failed_startup, failure_is_recorded, failure_step, hold_check, hold_use,
    prompt_belongs_to_startup, release_step, startup_lease_is_usable, FailureStep, HoldCheck,
    HoldUse, ReadyPrompt, ReleaseStep, StoredHold, WaitingPrompt,
};

#[test]
fn only_a_start_operation_identifies_a_startup() {
    assert!(startup_lease_is_usable(true, false, "operation", 1));
    assert!(!startup_lease_is_usable(false, false, "operation", 1));
    assert!(!startup_lease_is_usable(true, false, "", 1));
    assert!(!startup_lease_is_usable(true, false, "operation", 0));
    // A recovered startup keeps the identity of its origin.
    assert!(startup_lease_is_usable(true, true, "", 0));
    assert!(!startup_lease_is_usable(false, true, "operation", 1));
}

#[test]
fn a_failed_startup_keeps_its_prompt_and_hold() {
    assert!(agent_failed_startup(true, true, true));
    assert!(!agent_failed_startup(false, true, true));
    assert!(!agent_failed_startup(true, false, true));
    assert!(!agent_failed_startup(true, true, false));
}

#[test]
fn a_prompt_belongs_to_its_stored_startup() {
    assert!(prompt_belongs_to_startup(true, None));
    assert!(prompt_belongs_to_startup(true, Some(true)));
    assert!(!prompt_belongs_to_startup(true, Some(false)));
    assert!(!prompt_belongs_to_startup(false, None));
    assert!(!prompt_belongs_to_startup(false, Some(true)));
}

#[test]
fn a_failure_is_recorded_under_one_fence() {
    assert!(failure_is_recorded(true, Some(7), 7, Some(true)));
    assert!(!failure_is_recorded(false, Some(7), 7, Some(true)));
    assert!(!failure_is_recorded(true, Some(8), 7, Some(true)));
    assert!(!failure_is_recorded(true, None, 7, Some(true)));
    assert!(!failure_is_recorded(true, Some(7), 7, Some(false)));
    // The raw row is asked before its failure is decoded.
    assert!(failure_is_recorded(true, Some(7), 7, None));
    assert!(!failure_is_recorded(true, Some(8), 7, None));
}

#[test]
fn only_an_untouched_waiting_prompt_fails() {
    let waiting = WaitingPrompt {
        pending: true,
        fenced: false,
        queued: true,
        untouched: true,
    };
    assert_eq!(failure_step(false, waiting), FailureStep::Write);
    assert_eq!(failure_step(true, waiting), FailureStep::Confirm);
    for other in [
        WaitingPrompt {
            pending: false,
            ..waiting
        },
        WaitingPrompt {
            fenced: true,
            ..waiting
        },
        WaitingPrompt {
            queued: false,
            ..waiting
        },
        WaitingPrompt {
            untouched: false,
            ..waiting
        },
    ] {
        assert_eq!(failure_step(false, other), FailureStep::Refuse);
        assert_eq!(failure_step(true, other), FailureStep::Confirm);
    }
}

#[test]
fn a_prompt_is_released_once_for_its_ready_agent() {
    let ready = ReadyPrompt {
        pending: true,
        released_at: None,
        agent_ready: true,
        queued: true,
        leased: false,
    };
    assert_eq!(release_step(ready, 7), ReleaseStep::Write);
    for other in [
        ReadyPrompt {
            agent_ready: false,
            ..ready
        },
        ReadyPrompt {
            queued: false,
            ..ready
        },
        ReadyPrompt {
            leased: true,
            ..ready
        },
    ] {
        assert_eq!(release_step(other, 7), ReleaseStep::Refuse);
    }
    let released = ReadyPrompt {
        pending: false,
        released_at: Some(7),
        ..ready
    };
    assert_eq!(release_step(released, 7), ReleaseStep::Confirm);
    assert_eq!(release_step(released, 8), ReleaseStep::Refuse);
    assert_eq!(
        release_step(
            ReadyPrompt {
                released_at: None,
                ..released
            },
            7
        ),
        ReleaseStep::Refuse
    );
}

#[test]
fn a_hold_names_the_budget_of_its_prompt() {
    assert_eq!(hold_check(None, false, "command:a"), HoldCheck::Without);
    assert_eq!(hold_check(None, true, "command:a"), HoldCheck::Refuse);
    assert_eq!(
        hold_check(Some("command:a"), true, "command:a"),
        HoldCheck::Compare
    );
    assert_eq!(
        hold_check(Some("command:a"), false, "command:a"),
        HoldCheck::Refuse
    );
    assert_eq!(
        hold_check(Some("command:b"), true, "command:a"),
        HoldCheck::Refuse
    );
}

#[test]
fn a_used_or_foreign_hold_is_refused() {
    let hold = StoredHold {
        agent: Some("agent"),
        owner: Some("owner"),
        turn: false,
        generation: false,
        certification: false,
        valid_policy: true,
        unchanged: true,
    };
    let own = |hold| hold_use(hold, "agent", Some("owner"));
    assert_eq!(own(hold), HoldUse::Unused);
    for other in [
        StoredHold {
            agent: Some("other"),
            ..hold
        },
        StoredHold {
            agent: None,
            ..hold
        },
    ] {
        // The owner of another Agent is never read.
        assert_eq!(hold_use(other, "agent", None), HoldUse::Refuse);
        assert_eq!(own(other), HoldUse::Refuse);
    }
    for other in [
        StoredHold {
            owner: Some("other"),
            ..hold
        },
        StoredHold {
            owner: None,
            ..hold
        },
        StoredHold { turn: true, ..hold },
        StoredHold {
            generation: true,
            ..hold
        },
        StoredHold {
            certification: true,
            ..hold
        },
        StoredHold {
            valid_policy: false,
            ..hold
        },
        StoredHold {
            unchanged: false,
            ..hold
        },
    ] {
        assert_eq!(hold_use(other, "agent", None), HoldUse::ReadOwner);
        assert_eq!(own(other), HoldUse::Refuse);
    }
}
