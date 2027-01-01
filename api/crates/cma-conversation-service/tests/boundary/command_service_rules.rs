//! The rules of the command service at the edges of their times, identities and answers.
use cma_conversation_service::agent_command_service::{
    admission_rules::*, caller_rules::*, control_rules::*, credit_rules::*, event_context_rules::*,
    queue_rules::*, reading_rules::*, refresh_rules::*, replay_rules::*,
};
use cma_conversation_service::agent_command_worker::waiting_rules::WorkState;

const YES_NO: [bool; 2] = [false, true];
const CREDENTIALS: [Credential; 6] = [
    Credential::Retained,
    Credential::Delegated,
    Credential::Binding,
    Credential::Independent,
    Credential::IdentityProxy,
    Credential::RequestBoundRead,
];
const INTERFACES: [Interface; 5] = [
    Interface::UserInterface,
    Interface::Api,
    Interface::Trigger,
    Interface::Onboarding,
    Interface::Channel,
];
const WORKS: [Work; 6] = [
    Work::Message,
    Work::Steer,
    Work::Interrupt,
    Work::Answer(Decision::Allow),
    Work::Answer(Decision::Deny),
    Work::Answer(Decision::Abort),
];
const ENDS: [StoreEnd; 7] = [
    StoreEnd::Created,
    StoreEnd::Existing,
    StoreEnd::KnownAborted,
    StoreEnd::Conflict,
    StoreEnd::Unavailable,
    StoreEnd::Undecided,
    StoreEnd::Refused,
];
const STATES: [WorkState; 3] = [WorkState::Queued, WorkState::Running, WorkState::Ended];
const REFRESHES: [Refresh; 4] = [
    Refresh::Disabled,
    Refresh::Creation,
    Refresh::Retained,
    Refresh::RetainedControl,
];
const PERSON: Owner<'static> = Owner {
    person: true,
    subject: "subject-a",
};
const ORGANIZATION: Owner<'static> = Owner {
    person: false,
    subject: "subject-a",
};
const OTHER_PERSON: Owner<'static> = Owner {
    person: true,
    subject: "subject-b",
};
const AUTHORITY: Authority<'static> = Authority {
    id: "authority-a",
    policy_revision: 3,
    grant_revision: Some(5),
    replay_principal: Some("principal-a"),
};
const POLICY: Policy<'static> = Policy {
    sandbox: "sandbox-a",
    sandbox_created_at: "created-a",
    revision: 7,
};
const HOLDER: Holder<'static> = Holder {
    agent: "agent-a",
    owner: PERSON,
};
const HUMAN: Actor<'static> = Actor::Human {
    subject: "subject-a",
};

fn credentials_with(answer: fn(Credential) -> bool) -> Vec<Credential> {
    CREDENTIALS.into_iter().filter(|one| answer(*one)).collect()
}

fn other_authorities() -> [Authority<'static>; 6] {
    [
        Authority {
            id: "authority-b",
            ..AUTHORITY
        },
        Authority {
            policy_revision: 4,
            ..AUTHORITY
        },
        Authority {
            grant_revision: Some(6),
            ..AUTHORITY
        },
        Authority {
            grant_revision: None,
            ..AUTHORITY
        },
        Authority {
            replay_principal: Some("principal-b"),
            ..AUTHORITY
        },
        Authority {
            replay_principal: None,
            ..AUTHORITY
        },
    ]
}

fn other_policies() -> [Policy<'static>; 3] {
    [
        Policy {
            sandbox: "sandbox-b",
            ..POLICY
        },
        Policy {
            sandbox_created_at: "created-b",
            ..POLICY
        },
        Policy {
            revision: 8,
            ..POLICY
        },
    ]
}

#[test]
fn only_a_valid_subject_is_known() {
    assert!(known_caller(true, Some("subject")));
    assert!(!known_caller(true, None));
    assert!(!known_caller(false, Some("subject")));
    assert!(!known_caller(false, None));
}

#[test]
fn a_delegated_client_stays_in_the_api() {
    for interface in INTERFACES {
        for caller in [Caller::Human, Caller::Api, Caller::Other] {
            assert!(submission_interface(caller, interface));
        }
        assert_eq!(
            submission_interface(Caller::DelegatedApi, interface),
            interface == Interface::Api
        );
    }
}

#[test]
fn a_receipt_keeps_its_interface() {
    for saved in INTERFACES {
        for asked in INTERFACES {
            assert_eq!(same_interface(saved, asked), saved == asked);
        }
    }
}

#[test]
fn only_an_independent_credential_reads_receipts() {
    for credential in CREDENTIALS {
        let expected = if credential == Credential::Independent {
            Custody::Receipt
        } else {
            Custody::Admission
        };
        assert_eq!(lookup_custody(credential), expected);
    }
}

#[test]
fn send_now_needs_an_own_credential() {
    assert_eq!(
        credentials_with(send_now_credential),
        [
            Credential::Retained,
            Credential::Independent,
            Credential::IdentityProxy
        ]
    );
}

#[test]
fn a_control_receipt_needs_its_own_credential() {
    assert_eq!(
        credentials_with(receipt_credential),
        [
            Credential::Retained,
            Credential::Delegated,
            Credential::Independent
        ]
    );
}

#[test]
fn an_independent_credential_is_checked_last() {
    assert_eq!(
        credentials_with(rechecks_authority_last),
        [Credential::Independent]
    );
}

#[test]
fn an_ended_credential_wins_over_a_late_read() {
    assert_eq!(read_end(Some(0), 0), ReadEnd::Expired);
    assert_eq!(read_end(Some(0), 1), ReadEnd::Expired);
    assert_eq!(read_end(Some(1), 0), ReadEnd::Late);
    assert_eq!(read_end(None, 0), ReadEnd::Late);
    assert_eq!(read_end(Some(1), 1), ReadEnd::InTime);
    assert_eq!(read_end(None, u128::MAX), ReadEnd::InTime);
}

#[test]
fn the_earlier_end_binds() {
    assert_eq!(first_end(Ends::Open), FirstEnd::Open);
    assert_eq!(first_end(Ends::Left), FirstEnd::Left);
    assert_eq!(first_end(Ends::Right), FirstEnd::Right);
    for (left_after_right, expected) in [
        (0, FirstEnd::Left),
        (1, FirstEnd::Right),
        (u128::MAX, FirstEnd::Right),
    ] {
        assert_eq!(first_end(Ends::Both { left_after_right }), expected);
    }
}

#[test]
fn revision_zero_is_never_observed() {
    assert!(observed_revision(None));
    assert!(!observed_revision(Some(0)));
    assert!(observed_revision(Some(1)));
    assert!(observed_revision(Some(u64::MAX)));
}

#[test]
fn another_model_is_refused() {
    assert!(offered_model(None, None));
    assert!(offered_model(None, Some("model-a")));
    assert!(offered_model(Some("model-a"), Some("model-a")));
    assert!(!offered_model(Some("model-a"), Some("model-b")));
    assert!(!offered_model(Some("model-a"), None));
}

#[test]
fn a_pinned_policy_meets_its_revision() {
    for event in YES_NO {
        for checks in YES_NO {
            for current in [None, Some(4)] {
                assert!(pinned_binding(None, current, event, checks));
            }
            assert!(pinned_binding(Some(Some(4)), Some(4), event, checks));
            assert!(!pinned_binding(Some(Some(4)), Some(5), event, checks));
            assert!(!pinned_binding(Some(Some(4)), None, event, checks));
            assert!(pinned_binding(Some(None), None, event, checks));
            assert_eq!(
                pinned_binding(Some(None), Some(4), event, checks),
                !(event && checks)
            );
        }
    }
}

#[test]
fn a_task_needs_both_consents() {
    for (answers, may_answer, allowed, refused) in [
        (false, false, true, false),
        (false, true, true, false),
        (true, true, true, false),
        (true, false, true, true),
        (false, false, false, true),
        (false, true, false, true),
        (true, true, false, true),
        (true, false, false, true),
    ] {
        assert_eq!(task_refused(answers, may_answer, allowed), refused);
    }
}

#[test]
fn a_refused_command_is_looked_up_first() {
    for asked in YES_NO {
        for (money, refused) in [(true, false), (false, true), (true, true)] {
            assert_eq!(
                first_lookup(money, refused, asked),
                FirstLookup::AnyInterface
            );
        }
    }
    assert_eq!(first_lookup(false, false, true), FirstLookup::SameInterface);
    assert_eq!(first_lookup(false, false, false), FirstLookup::Skip);
}

#[test]
fn the_last_attempt_is_not_refreshed() {
    for refresh in REFRESHES {
        let open = refresh != Refresh::Disabled;
        for (attempt, attempts, left) in [
            (0, 2, true),
            (1, 2, false),
            (2, 2, false),
            (3, 2, false),
            (0, 1, false),
            (0, 0, false),
            (usize::MAX - 2, usize::MAX, true),
            (usize::MAX - 1, usize::MAX, false),
        ] {
            assert_eq!(may_refresh(refresh, attempt, attempts), open && left);
        }
    }
}

#[test]
fn only_a_known_abort_is_repeated() {
    for end in ENDS {
        assert_eq!(repeats_admission(end, true), end == StoreEnd::KnownAborted);
        assert!(!repeats_admission(end, false));
    }
}

#[test]
fn only_an_unbound_api_message_recovers() {
    for interface in INTERFACES {
        for work in WORKS {
            assert_eq!(
                recovers_receipt(None, None, interface, work),
                interface == Interface::Api && work == Work::Message
            );
        }
    }
    assert!(!recovers_receipt(
        Some(None),
        None,
        Interface::Api,
        Work::Message
    ));
    assert!(!recovers_receipt(
        Some(Some(1)),
        None,
        Interface::Api,
        Work::Message
    ));
    assert!(!recovers_receipt(
        None,
        Some(1),
        Interface::Api,
        Work::Message
    ));
}

#[test]
fn a_lost_answer_is_uncertain() {
    for end in ENDS {
        let expected = match end {
            StoreEnd::Unavailable => Recovery::Uncertain,
            StoreEnd::Conflict | StoreEnd::KnownAborted => Recovery::Stale,
            _ => Recovery::Keep,
        };
        assert_eq!(conflict_recovery(end), expected, "{end:?}");
    }
}

#[test]
fn a_conflict_returns_only_ended_commands() {
    for state in STATES {
        assert!(!recovered_receipt(Recovery::Keep, state));
        assert!(recovered_receipt(Recovery::Uncertain, state));
        assert_eq!(
            recovered_receipt(Recovery::Stale, state),
            state == WorkState::Ended
        );
    }
}

#[test]
fn an_owner_is_a_kind_and_a_subject() {
    assert!(same_owner(PERSON, PERSON));
    assert!(same_owner(ORGANIZATION, ORGANIZATION));
    assert!(!same_owner(PERSON, ORGANIZATION));
    assert!(!same_owner(PERSON, OTHER_PERSON));
}

#[test]
fn an_authority_is_four_values() {
    assert!(same_authority(AUTHORITY, AUTHORITY));
    for other in other_authorities() {
        assert!(!same_authority(AUTHORITY, other), "{other:?}");
        assert!(!same_authority(other, AUTHORITY), "{other:?}");
        assert!(same_authority(other, other), "{other:?}");
    }
}

#[test]
fn a_policy_belongs_to_one_sandbox() {
    assert!(same_policy(POLICY, POLICY));
    for other in other_policies() {
        assert!(!same_policy(POLICY, other), "{other:?}");
    }
}

#[test]
fn a_changed_scope_is_named_first() {
    let first = Observation {
        scope: "scope-a",
        owner: PERSON,
        authority: AUTHORITY,
        policy: POLICY,
    };
    assert_eq!(changed_observation(first, first), None);
    for policy in other_policies() {
        let changed = Observation { policy, ..first };
        assert_eq!(
            changed_observation(first, changed),
            Some(RefreshRefusal::Policy)
        );
        for authority in other_authorities() {
            let changed = Observation {
                authority,
                ..changed
            };
            assert_eq!(
                changed_observation(first, changed),
                Some(RefreshRefusal::Authorization)
            );
            for changed in [
                Observation {
                    scope: "scope-b",
                    ..changed
                },
                Observation {
                    owner: ORGANIZATION,
                    ..changed
                },
                Observation {
                    owner: OTHER_PERSON,
                    ..changed
                },
            ] {
                assert_eq!(
                    changed_observation(first, changed),
                    Some(RefreshRefusal::Scope)
                );
            }
        }
    }
}

#[test]
fn one_changed_field_refuses_the_target() {
    assert_eq!(changed_target(0), None);
    for fields in [1, 2, usize::MAX] {
        assert_eq!(changed_target(fields), Some(RefreshRefusal::Target));
    }
}

#[test]
fn a_changed_scope_never_recovers() {
    for binding in [None, Some(2)] {
        assert_eq!(refresh_decision(None, binding), RefreshDecision::Retry);
        assert_eq!(
            refresh_decision(Some(RefreshRefusal::Scope), binding),
            RefreshDecision::Conflict
        );
        for refusal in [
            RefreshRefusal::Authorization,
            RefreshRefusal::Policy,
            RefreshRefusal::Target,
        ] {
            let expected = if binding.is_none() {
                RefreshDecision::RecoverTerminal
            } else {
                RefreshDecision::Conflict
            };
            assert_eq!(refresh_decision(Some(refusal), binding), expected);
        }
    }
}

#[test]
fn the_direct_path_needs_one_transaction() {
    for money in YES_NO {
        for claim in YES_NO {
            for access in YES_NO {
                assert_eq!(
                    direct_supported(money, claim, access),
                    (money, claim, access) == (false, true, true)
                );
            }
        }
    }
}

#[test]
fn the_direct_path_is_for_the_subject_itself() {
    let own = Direct {
        work: Work::Message,
        answered_by_person: false,
        expected_revision: None,
        requested_model: None,
        may_use_sandboxes: true,
        credential: Credential::Retained,
        caller: Caller::Human,
        actor: Some("subject-a"),
        subject: "subject-a",
        credential_left: None,
    };
    for work in WORKS {
        for answered_by_person in YES_NO {
            let asked = Direct {
                work,
                answered_by_person,
                ..own
            };
            let answer = matches!(work, Work::Answer(_));
            assert_eq!(
                direct_caller(asked),
                !answer || answered_by_person,
                "{work:?}"
            );
        }
    }
    for credential in CREDENTIALS {
        assert_eq!(
            direct_caller(Direct { credential, ..own }),
            !matches!(
                credential,
                Credential::Binding | Credential::RequestBoundRead
            )
        );
    }
    for (caller, direct) in [
        (Caller::Human, true),
        (Caller::Api, true),
        (Caller::DelegatedApi, false),
        (Caller::Other, false),
    ] {
        assert_eq!(direct_caller(Direct { caller, ..own }), direct);
    }
    assert!(direct_caller(Direct {
        credential_left: Some(1),
        ..own
    }));
    for refused in [
        Direct {
            expected_revision: Some(1),
            ..own
        },
        Direct {
            requested_model: Some("model"),
            ..own
        },
        Direct {
            may_use_sandboxes: false,
            ..own
        },
        Direct { actor: None, ..own },
        Direct {
            actor: Some("subject-b"),
            ..own
        },
        Direct {
            credential_left: Some(0),
            ..own
        },
    ] {
        assert!(!direct_caller(refused), "{refused:?}");
    }
}

#[test]
fn a_direct_command_keeps_its_key() {
    assert!(direct_command("a", "a", false, false, Predecessor::Absent));
    assert!(!direct_command("a", "b", false, false, Predecessor::Absent));
    assert!(!direct_command("a", "a", true, false, Predecessor::Absent));
    assert!(!direct_command("a", "a", false, true, Predecessor::Absent));
    assert!(!direct_command("a", "a", false, false, Predecessor::Turn));
    assert!(!direct_command(
        "a",
        "a",
        false,
        false,
        Predecessor::Refused
    ));
}

#[test]
fn the_store_returns_the_named_command() {
    assert!(own_command("command-a", "command-a"));
    assert!(!own_command("command-a", "command-b"));
    assert!(!own_command("", "command-a"));
}

#[test]
fn a_repeated_stop_wakes_nobody() {
    for work in WORKS {
        assert_eq!(new_stop(work, "a", "a"), work == Work::Interrupt);
        assert!(!new_stop(work, "a", "b"));
    }
}

#[test]
fn only_the_ready_owner_wakes() {
    assert!(wakes_worker(true, true));
    assert!(!wakes_worker(true, false));
    assert!(!wakes_worker(false, true));
    assert!(!wakes_worker(false, false));
}

#[test]
fn a_stop_costs_nothing() {
    for work in WORKS {
        assert_eq!(
            billable_command(work),
            !matches!(work, Work::Interrupt | Work::Answer(Decision::Abort)),
            "{work:?}"
        );
    }
}

#[test]
fn a_hold_stays_with_the_command_it_pays_for() {
    let held = Paid {
        command: "command-a",
        response: "response-a",
    };
    let saved = Saved {
        command: "command-a",
        response: Some("response-a"),
    };
    for end in ENDS {
        let expected = matches!(
            end,
            StoreEnd::KnownAborted | StoreEnd::Conflict | StoreEnd::Refused
        );
        assert_eq!(hold_refused(end, Some(held), Some(saved)), expected);
    }
    for other in [
        None,
        Some(Saved {
            command: "command-b",
            ..saved
        }),
        Some(Saved {
            response: Some("response-b"),
            ..saved
        }),
        Some(Saved {
            response: None,
            ..saved
        }),
    ] {
        assert!(hold_refused(StoreEnd::Existing, Some(held), other));
        for end in [
            StoreEnd::Created,
            StoreEnd::Undecided,
            StoreEnd::Unavailable,
        ] {
            assert!(!hold_refused(end, Some(held), other), "{end:?}");
        }
    }
    assert!(hold_refused(StoreEnd::Existing, None, Some(saved)));
}

#[test]
fn a_grant_comes_before_a_fence() {
    for append in YES_NO {
        for fence in [None, Some(0), Some(9)] {
            assert_eq!(reservation_route(true, fence, append), Route::Launch);
        }
        for fence in [0, 9] {
            assert_eq!(
                reservation_route(false, Some(fence), append),
                Route::Fenced(fence)
            );
        }
    }
    assert_eq!(reservation_route(false, None, true), Route::Append);
    assert_eq!(reservation_route(false, None, false), Route::Ordinary);
}

#[test]
fn only_a_created_command_keeps_the_answer() {
    assert!(!keeps_outer_answer(None));
    for end in ENDS {
        assert_eq!(keeps_outer_answer(Some(end)), end == StoreEnd::Created);
    }
}

#[test]
fn only_a_sealed_personal_command_skips_the_fence() {
    for end in ENDS.into_iter().map(Some).chain([None]) {
        for money in YES_NO {
            for sealed in YES_NO {
                for personal in YES_NO {
                    let skips = end == Some(StoreEnd::Created) && !money && sealed && personal;
                    assert_eq!(final_fence(money, end, sealed, personal), !skips);
                }
            }
        }
    }
}

#[test]
fn a_personal_command_belongs_to_its_caller() {
    let asked = |bound, ends, permitted, owner| {
        personal_command(bound, ends, permitted, owner, "subject-a")
    };
    assert!(asked(false, false, true, Some(PERSON)));
    assert!(!asked(true, false, true, Some(PERSON)));
    assert!(!asked(false, true, true, Some(PERSON)));
    assert!(!asked(false, false, false, Some(PERSON)));
    for owner in [None, Some(ORGANIZATION), Some(OTHER_PERSON)] {
        assert!(!asked(false, false, true, owner));
    }
}

#[test]
fn a_pinned_admission_is_not_observed_again() {
    assert!(!pinned_observation(None, None));
    assert!(pinned_observation(Some(1), None));
    assert!(pinned_observation(None, Some(1)));
    assert!(pinned_observation(Some(1), Some(1)));
}

fn retained() -> Retained<'static> {
    Retained {
        pinned: None,
        stop_requested: false,
        conversation: Some("conversation"),
        runtime_generation: Some(2),
        booted: true,
        parent: ParentState::Active,
        state: AgentState::Working,
        active_turn: Some(3),
        may_interrupt: true,
        may_steer: true,
    }
}

fn order_of(work: Work) -> Option<Order> {
    (work == Work::Message).then_some(Order::Append)
}

#[test]
fn only_a_running_turn_is_controlled_again() {
    let states = [
        AgentState::Ready,
        AgentState::Working,
        AgentState::WaitingApproval,
        AgentState::Other,
    ];
    for state in states {
        for active_turn in [None, Some(3)] {
            let agent = Retained {
                state,
                active_turn,
                ..retained()
            };
            for work in WORKS {
                let control = active_turn.is_some()
                    && match work {
                        Work::Message => false,
                        Work::Interrupt => {
                            matches!(state, AgentState::Working | AgentState::WaitingApproval)
                        }
                        Work::Steer => state == AgentState::Working,
                        Work::Answer(_) => state == AgentState::WaitingApproval,
                    };
                let expected = if control {
                    Refresh::RetainedControl
                } else if work == Work::Message && state != AgentState::Other {
                    Refresh::Retained
                } else {
                    Refresh::Disabled
                };
                assert_eq!(
                    retained_refresh(agent, work, order_of(work), false),
                    expected,
                    "{work:?} {state:?} {active_turn:?}"
                );
            }
        }
    }
    for (order, event, expected) in [
        (Some(Order::Append), false, Refresh::Retained),
        (Some(Order::AfterLatestTurn), false, Refresh::Retained),
        (Some(Order::AfterTurn), false, Refresh::Disabled),
        (Some(Order::InterruptAfterTurn), false, Refresh::Disabled),
        (None, false, Refresh::Disabled),
        (Some(Order::Append), true, Refresh::Disabled),
        (Some(Order::AfterLatestTurn), true, Refresh::Disabled),
    ] {
        assert_eq!(
            retained_refresh(retained(), Work::Message, order, event),
            expected
        );
    }
    for (agent, work) in [
        (
            Retained {
                may_interrupt: false,
                ..retained()
            },
            Work::Interrupt,
        ),
        (
            Retained {
                may_steer: false,
                ..retained()
            },
            Work::Steer,
        ),
    ] {
        assert_eq!(
            retained_refresh(agent, work, None, false),
            Refresh::Disabled
        );
    }
    for agent in [
        Retained {
            pinned: Some(None),
            ..retained()
        },
        Retained {
            pinned: Some(Some(1)),
            ..retained()
        },
        Retained {
            stop_requested: true,
            ..retained()
        },
        Retained {
            conversation: None,
            ..retained()
        },
        Retained {
            runtime_generation: None,
            ..retained()
        },
        Retained {
            booted: false,
            ..retained()
        },
        Retained {
            parent: ParentState::Other,
            ..retained()
        },
    ] {
        for work in WORKS {
            assert_eq!(
                retained_refresh(agent, work, order_of(work), false),
                Refresh::Disabled,
                "{agent:?}"
            );
        }
    }
}

#[test]
fn a_message_follows_only_a_running_turn() {
    for refresh in REFRESHES {
        assert_eq!(follows_turn(refresh, Some(0)), refresh == Refresh::Retained);
        assert!(!follows_turn(refresh, None));
    }
}

#[test]
fn a_new_binding_changes_the_target() {
    for refresh in REFRESHES {
        assert_eq!(
            gained_binding(refresh, Some(1)),
            matches!(refresh, Refresh::Retained | Refresh::RetainedControl)
        );
        assert!(!gained_binding(refresh, None));
    }
}

#[test]
fn a_revision_never_goes_back() {
    assert!(regressed(5, 4));
    assert!(!regressed(5, 5));
    assert!(!regressed(5, 6));
    assert!(regressed(u64::MAX, 0));
}

#[test]
fn no_control_without_a_conversation() {
    for interrupt in YES_NO {
        for steer in YES_NO {
            assert_eq!(
                runtime_support(true, interrupt, steer),
                Support {
                    cancel: interrupt,
                    steer,
                    resolve_approval: true
                }
            );
            assert_eq!(
                runtime_support(false, interrupt, steer),
                Support {
                    cancel: false,
                    steer: false,
                    resolve_approval: false
                }
            );
        }
    }
}

#[test]
fn each_control_has_its_own_support() {
    for cancel in YES_NO {
        for steer in YES_NO {
            for resolve_approval in YES_NO {
                let support = Support {
                    cancel,
                    steer,
                    resolve_approval,
                };
                for work in WORKS {
                    let expected = match work {
                        Work::Message => false,
                        Work::Interrupt => cancel,
                        Work::Steer => steer,
                        Work::Answer(_) => resolve_approval,
                    };
                    assert_eq!(supported_control(support, work), expected);
                }
            }
        }
    }
}

#[test]
fn only_a_first_stop_skips_the_inspection() {
    let stop = Control {
        work: Work::Interrupt,
        supported: true,
        recovering: false,
        expected_revision: 4,
        observed_revision: 6,
        target_turn: 3,
    };
    assert_eq!(control_inspection(stop, 6, Some(3)), Inspection::Skip);
    assert_eq!(
        control_inspection(
            Control {
                expected_revision: 6,
                ..stop
            },
            6,
            Some(3)
        ),
        Inspection::Skip
    );
    for revision in [5, 7] {
        assert_eq!(
            control_inspection(stop, revision, Some(3)),
            Inspection::Stale
        );
    }
    for turn in [None, Some(2), Some(4)] {
        assert_eq!(control_inspection(stop, 6, turn), Inspection::Ask);
    }
    for control in [
        Control {
            supported: false,
            ..stop
        },
        Control {
            recovering: true,
            ..stop
        },
        Control {
            expected_revision: 7,
            ..stop
        },
    ] {
        assert_eq!(control_inspection(control, 6, Some(3)), Inspection::Ask);
    }
    for work in WORKS {
        let expected = if work == Work::Interrupt {
            Inspection::Skip
        } else {
            Inspection::Ask
        };
        assert_eq!(
            control_inspection(Control { work, ..stop }, 6, Some(3)),
            expected
        );
    }
}

#[test]
fn only_a_conflicting_stop_is_observed_again() {
    for end in ENDS {
        for work in WORKS {
            let stop = end == StoreEnd::Conflict && work == Work::Interrupt;
            assert_eq!(observes_stop_again(end, work, Some(1)), stop);
            assert!(!observes_stop_again(end, work, Some(0)));
            assert!(!observes_stop_again(end, work, None));
        }
    }
}

#[test]
fn an_old_observation_is_refused() {
    assert!(newer_observation(6, 5, 6, 1));
    assert!(newer_observation(7, 5, 6, u128::MAX));
    assert!(!newer_observation(5, 5, 5, 1));
    assert!(!newer_observation(6, 5, 7, 1));
    assert!(!newer_observation(6, 5, 6, 0));
}

#[test]
fn a_message_does_not_replace_itself() {
    assert!(another_response("response-a", "response-b"));
    assert!(!another_response("response-a", "response-a"));
}

#[test]
fn an_ended_response_is_not_active() {
    for state in STATES {
        let open = state != WorkState::Ended;
        assert_eq!(active_target(state, Some(3), Some(3)), open);
        for (turn, active) in [
            (Some(3), Some(4)),
            (Some(3), None),
            (None, Some(3)),
            (None, None),
        ] {
            assert!(!active_target(state, turn, active));
        }
    }
}

#[test]
fn send_now_needs_every_condition() {
    let view = SendNow {
        target_active: true,
        may_cancel: true,
        credential: Credential::Retained,
        store_supports: true,
        needs_money: false,
        may_operate: true,
        may_interact: true,
    };
    for credential in CREDENTIALS {
        assert_eq!(
            offers_send_now(SendNow { credential, ..view }),
            send_now_credential(credential)
        );
    }
    for hidden in [
        SendNow {
            target_active: false,
            ..view
        },
        SendNow {
            may_cancel: false,
            ..view
        },
        SendNow {
            store_supports: false,
            ..view
        },
        SendNow {
            needs_money: true,
            ..view
        },
        SendNow {
            may_operate: false,
            ..view
        },
        SendNow {
            may_interact: false,
            ..view
        },
    ] {
        assert!(!offers_send_now(hidden), "{hidden:?}");
    }
}

fn actors() -> Vec<Actor<'static>> {
    let channel = |bridge, grant, platform, chat, sender| Actor::Channel {
        bridge,
        grant,
        platform,
        chat,
        sender,
    };
    vec![
        HUMAN,
        Actor::Human {
            subject: "subject-b",
        },
        Actor::Api {
            subject: "subject-a",
            delegation: None,
        },
        Actor::Api {
            subject: "subject-b",
            delegation: None,
        },
        Actor::Api {
            subject: "subject-a",
            delegation: Some("delegation-a"),
        },
        Actor::Api {
            subject: "subject-a",
            delegation: Some("delegation-b"),
        },
        Actor::Trigger {
            subject: "subject-a",
            launch: "launch-a",
        },
        Actor::Trigger {
            subject: "subject-b",
            launch: "launch-a",
        },
        Actor::Trigger {
            subject: "subject-a",
            launch: "launch-b",
        },
        channel("a", "a", "a", "a", "a"),
        channel("b", "a", "a", "a", "a"),
        channel("a", "b", "a", "a", "a"),
        channel("a", "a", "b", "a", "a"),
        channel("a", "a", "a", "b", "a"),
        channel("a", "a", "a", "a", "b"),
    ]
}

#[test]
fn an_actor_is_a_kind_and_its_fields() {
    let actors = actors();
    for (left, one) in actors.iter().enumerate() {
        for (right, other) in actors.iter().enumerate() {
            assert_eq!(same_actor(*one, *other), left == right, "{one:?} {other:?}");
        }
    }
}

fn other_holders() -> [Holder<'static>; 3] {
    [
        Holder {
            agent: "agent-b",
            ..HOLDER
        },
        Holder {
            owner: ORGANIZATION,
            ..HOLDER
        },
        Holder {
            owner: OTHER_PERSON,
            ..HOLDER
        },
    ]
}

#[test]
fn a_record_has_one_agent_and_one_owner() {
    assert!(same_holder(HOLDER, HOLDER));
    for other in other_holders() {
        assert!(!same_holder(HOLDER, other), "{other:?}");
    }
}

#[test]
fn a_new_agent_has_a_new_creation_time() {
    assert!(same_agent_creation(Some("created-a"), "created-a"));
    assert!(!same_agent_creation(Some("created-b"), "created-a"));
    assert!(!same_agent_creation(None, "created-a"));
}

#[test]
fn a_receipt_answers_one_key() {
    let key = Key {
        scope: "scope-a",
        digest: "digest-a",
    };
    assert!(same_key(key, key));
    assert!(!same_key(
        key,
        Key {
            scope: "scope-b",
            ..key
        }
    ));
    assert!(!same_key(
        key,
        Key {
            digest: "digest-b",
            ..key
        }
    ));
}

#[test]
fn a_control_receipt_has_one_reader() {
    let reader = ReceiptHolder {
        holder: HOLDER,
        actor: HUMAN,
        agent_created_at: "created-a",
    };
    assert!(same_receipt_holder(reader, reader));
    for holder in other_holders() {
        assert!(!same_receipt_holder(
            reader,
            ReceiptHolder { holder, ..reader }
        ));
    }
    for actor in actors().into_iter().skip(1) {
        assert!(!same_receipt_holder(
            reader,
            ReceiptHolder { actor, ..reader }
        ));
    }
    assert!(!same_receipt_holder(
        reader,
        ReceiptHolder {
            agent_created_at: "created-b",
            ..reader
        }
    ));
}

#[test]
fn only_a_stop_has_a_receipt_to_read() {
    for work in WORKS {
        assert_eq!(readable_receipt(work), work == Work::Interrupt, "{work:?}");
    }
}

#[test]
fn another_intent_is_a_conflict() {
    assert!(same_intent("fingerprint-a", "fingerprint-a"));
    assert!(!same_intent("fingerprint-a", "fingerprint-b"));
}

#[test]
fn an_earlier_agent_keeps_its_commands() {
    assert!(admitted_before_agent(4, 5));
    assert!(!admitted_before_agent(5, 5));
    assert!(!admitted_before_agent(6, 5));
    assert!(admitted_before_agent(-1, 0));
    assert!(admitted_before_agent(i128::MIN, i128::MAX));
}

#[test]
fn a_record_names_its_response() {
    assert!(named_response(Some("response-a"), "response-a"));
    assert!(!named_response(Some("response-b"), "response-a"));
    assert!(!named_response(None, "response-a"));
}

fn response() -> Response<'static> {
    Response {
        id: Some("response-a"),
        holder: HOLDER,
        work: Work::Message,
    }
}

#[test]
fn a_foreign_response_is_concealed() {
    let read = |saved, owner| read_answer(saved, "response-a", "agent-a", owner);
    for work in WORKS {
        let saved = Response { work, ..response() };
        let own = if work == Work::Message {
            ReadAnswer::Readable
        } else {
            ReadAnswer::Damaged
        };
        assert_eq!(read(saved, Some(PERSON)), own);
        assert_eq!(read(saved, Some(ORGANIZATION)), ReadAnswer::Concealed);
        assert_eq!(read(saved, Some(OTHER_PERSON)), ReadAnswer::Concealed);
        assert_eq!(read(saved, None), ReadAnswer::Unscoped);
        for owner in [None, Some(PERSON), Some(ORGANIZATION)] {
            let foreign = Response {
                holder: Holder {
                    agent: "agent-b",
                    ..HOLDER
                },
                ..saved
            };
            assert_eq!(read(foreign, owner), ReadAnswer::Concealed);
            for id in [None, Some("response-b")] {
                assert_eq!(read(Response { id, ..saved }, owner), ReadAnswer::Damaged);
                assert_eq!(read(Response { id, ..foreign }, owner), ReadAnswer::Damaged);
            }
        }
    }
}

#[test]
fn only_an_own_message_shows_controls() {
    let shown = |saved| controlled_response(saved, "response-a", HOLDER);
    for work in WORKS {
        assert_eq!(
            shown(Response { work, ..response() }),
            work == Work::Message
        );
    }
    for holder in other_holders() {
        assert!(!shown(Response {
            holder,
            ..response()
        }));
    }
    for id in [None, Some("response-b")] {
        assert!(!shown(Response { id, ..response() }));
    }
}

#[test]
fn a_guest_sees_no_metadata() {
    assert!(shows_metadata(true, None));
    assert!(shows_metadata(false, Some(1)));
    assert!(shows_metadata(true, Some(1)));
    assert!(!shows_metadata(false, None));
}

#[test]
fn an_organization_is_no_personal_owner() {
    assert!(personal_owner(PERSON, "subject-a"));
    assert!(!personal_owner(ORGANIZATION, "subject-a"));
    assert!(!personal_owner(OTHER_PERSON, "subject-a"));
}

#[test]
fn only_the_owner_sees_a_review() {
    assert!(shows_review(true, PERSON, "subject-a"));
    assert!(!shows_review(false, PERSON, "subject-a"));
    assert!(!shows_review(true, ORGANIZATION, "subject-a"));
    assert!(!shows_review(true, OTHER_PERSON, "subject-a"));
}

#[test]
fn a_review_page_has_bounds() {
    let last = i64::MAX as u64;
    assert!(review_page(0, 1, 100));
    assert!(review_page(last, 100, 100));
    assert!(!review_page(last + 1, 1, 100));
    assert!(!review_page(0, 0, 100));
    assert!(!review_page(0, 101, 100));
}

#[test]
fn an_ended_command_needs_no_review() {
    for state in STATES {
        assert_eq!(
            review_item(HOLDER, HOLDER, state, true),
            state != WorkState::Ended
        );
        assert!(!review_item(HOLDER, HOLDER, state, false));
        for other in other_holders() {
            assert!(!review_item(other, HOLDER, state, true));
        }
    }
}

#[test]
fn a_second_read_finds_the_same_command() {
    let key = |digest, target_turn| ReadKey {
        digest,
        target_turn,
    };
    for turn in [None, Some(3)] {
        assert!(same_read(key("a", turn), key("a", turn)));
        assert!(!same_read(key("a", turn), key("b", turn)));
        assert!(!same_read(key("a", turn), key("a", Some(4))));
        assert!(!same_read(key("a", Some(4)), key("a", turn)));
    }
    assert!(!same_read(key("a", Some(3)), key("a", None)));
}

#[test]
fn the_source_is_compared_before_a_replay() {
    assert!(asks_source(false, true));
    assert!(!asks_source(true, true));
    assert!(!asks_source(false, false));
    assert!(!asks_source(true, false));
}

#[test]
fn a_changed_source_needs_a_review() {
    for source in [None, Some(true), Some(false)] {
        assert!(response_review(true, source));
        assert_eq!(response_review(false, source), source == Some(false));
    }
}

#[test]
fn a_snapshot_serves_only_the_owner() {
    for personal in YES_NO {
        for shared in YES_NO {
            for replay in YES_NO {
                assert_eq!(
                    reads_snapshot(personal, shared, replay),
                    (personal, shared, replay) == (true, false, false)
                );
            }
        }
    }
}

#[test]
fn only_a_message_opens_a_response() {
    for work in WORKS {
        assert_eq!(opens_response(work), work == Work::Message, "{work:?}");
    }
}

#[test]
fn a_binding_sets_only_the_time_of_messages() {
    for work in WORKS {
        for binding in [0, 60, u32::MAX] {
            let expected = if work == Work::Message {
                u64::from(binding)
            } else {
                300
            };
            assert_eq!(queue_seconds(work, Some(binding), 300), expected);
        }
        assert_eq!(queue_seconds(work, None, 300), 300);
    }
}

#[test]
fn a_given_revision_is_kept() {
    assert_eq!(reserved_revision(Some(4), 9), 4);
    assert_eq!(reserved_revision(Some(9), 4), 9);
    assert_eq!(reserved_revision(None, 9), 9);
}

#[test]
fn paid_work_is_always_fenced() {
    assert!(fences_custody(true, true));
    assert!(fences_custody(true, false));
    assert!(fences_custody(false, false));
    assert!(!fences_custody(false, true));
}

#[test]
fn an_unpaid_command_needs_its_receipt() {
    assert!(unpaid_refusal(true, false));
    assert!(!unpaid_refusal(true, true));
    assert!(!unpaid_refusal(false, false));
    assert!(!unpaid_refusal(false, true));
}

#[test]
fn the_last_edit_ends_the_attempts() {
    assert!(!last_edit(1, 3));
    assert!(!last_edit(2, 3));
    assert!(last_edit(3, 3));
    assert!(last_edit(4, 3));
}

#[test]
fn an_edit_keeps_its_scope() {
    let first = EditScope {
        agent_created_at: "created-a",
        workspace: "workspace-a",
        workspace_created_at: Some("created-a"),
        worktree: "worktree-a",
        runtime_generation: Some(2),
        actor: HUMAN,
        owner: PERSON,
        authority: AUTHORITY,
        policy: POLICY,
    };
    assert!(same_edit_scope(first, first));
    let unknown = EditScope {
        workspace_created_at: None,
        runtime_generation: None,
        ..first
    };
    assert!(same_edit_scope(unknown, unknown));
    let mut changed = vec![
        EditScope {
            agent_created_at: "created-b",
            ..first
        },
        EditScope {
            workspace: "workspace-b",
            ..first
        },
        EditScope {
            workspace_created_at: Some("created-b"),
            ..first
        },
        EditScope {
            workspace_created_at: None,
            ..first
        },
        EditScope {
            worktree: "worktree-b",
            ..first
        },
        EditScope {
            runtime_generation: Some(3),
            ..first
        },
        EditScope {
            runtime_generation: None,
            ..first
        },
        EditScope {
            owner: ORGANIZATION,
            ..first
        },
        EditScope {
            owner: OTHER_PERSON,
            ..first
        },
    ];
    changed.extend(
        actors()
            .into_iter()
            .skip(1)
            .map(|actor| EditScope { actor, ..first }),
    );
    changed.extend(
        other_authorities()
            .into_iter()
            .map(|authority| EditScope { authority, ..first }),
    );
    changed.extend(
        other_policies()
            .into_iter()
            .map(|policy| EditScope { policy, ..first }),
    );
    for other in changed {
        assert!(!same_edit_scope(first, other), "{other:?}");
        assert!(!same_edit_scope(other, first), "{other:?}");
    }
}

#[test]
fn only_a_waiting_first_message_is_named() {
    let message = FirstMessage {
        waits: true,
        command: "command-a",
        response: Some("response-a"),
    };
    let named = |message| cancels_first_message(message, "command-a", "response-a");
    assert!(named(Some(message)));
    assert!(!named(None));
    for other in [
        FirstMessage {
            waits: false,
            ..message
        },
        FirstMessage {
            command: "command-b",
            ..message
        },
        FirstMessage {
            response: Some("response-b"),
            ..message
        },
        FirstMessage {
            response: None,
            ..message
        },
    ] {
        assert!(!named(Some(other)), "{other:?}");
    }
}

#[test]
fn a_first_message_needs_its_owner() {
    for owned in [None, Some("agent-a"), Some("agent-b")] {
        assert!(cancels_at_once(false, owned, "agent-a"));
        assert_eq!(
            cancels_at_once(true, owned, "agent-a"),
            owned == Some("agent-a")
        );
    }
}

#[test]
fn an_ended_source_is_refused() {
    assert!(!source_ended(1_000_000_001, 1_000_000_000));
    assert!(source_ended(1_000_000_000, 1_000_000_000));
    assert!(source_ended(0, 1));
    assert!(!source_ended(u128::MAX, 0));
}

#[test]
fn a_continuation_waits_at_most_a_day() {
    assert_eq!(continuation_end(1_060, 1_000), 1_060);
    assert_eq!(continuation_end(87_399, 1_000), 87_399);
    assert_eq!(continuation_end(87_400, 1_000), 87_400);
    assert_eq!(continuation_end(87_401, 1_000), 87_400);
    assert_eq!(continuation_end(u64::MAX, 1_000), 87_400);
    assert_eq!(continuation_end(u64::MAX, u64::MAX), u64::MAX);
    assert_eq!(continuation_end(u64::MAX, u64::MAX - 86_400), u64::MAX);
    assert_eq!(continuation_end(u64::MAX, u64::MAX - 86_401), u64::MAX - 1);
}

#[test]
fn a_window_has_one_agent() {
    assert!(same_window("agent-a", "created-a", "agent-a", "created-a"));
    assert!(!same_window("agent-b", "created-a", "agent-a", "created-a"));
    assert!(!same_window("agent-a", "created-b", "agent-a", "created-a"));
}

fn dispatched(work: Work) -> Dispatched<'static> {
    Dispatched {
        command: "command-a",
        holder: HOLDER,
        work,
        response: None,
        target_turn: Some(7),
        claimed_command: "command-a",
        claimed_agent: "agent-a",
        operation: 9,
        turn: 7,
        fenced_at: "time-a",
    }
}

#[test]
fn a_turn_has_one_message() {
    let saved = dispatched(Work::Message);
    let seen = StartedTurn {
        command: "command-a",
        holder: HOLDER,
        turn: 7,
        sequence: 7,
        appended_at: "time-a",
    };
    assert!(turn_command(saved, seen));
    for work in WORKS {
        assert_eq!(
            turn_command(Dispatched { work, ..saved }, seen),
            work == Work::Message
        );
    }
    for holder in other_holders() {
        assert!(!turn_command(Dispatched { holder, ..saved }, seen));
    }
    for other in [
        Dispatched {
            command: "command-b",
            ..saved
        },
        Dispatched {
            claimed_command: "command-b",
            ..saved
        },
        Dispatched {
            claimed_agent: "agent-b",
            ..saved
        },
        Dispatched { turn: 8, ..saved },
        Dispatched {
            fenced_at: "time-b",
            ..saved
        },
    ] {
        assert!(!turn_command(other, seen), "{other:?}");
    }
    assert!(!turn_command(
        saved,
        StartedTurn {
            sequence: 8,
            ..seen
        }
    ));
}

#[test]
fn a_steering_names_an_earlier_turn() {
    let saved = dispatched(Work::Steer);
    let seen = SteeringMessage {
        holder: HOLDER,
        operation: 9,
        appended_at: "time-a",
    };
    assert!(steering_command(saved, seen));
    for work in WORKS {
        assert_eq!(
            steering_command(Dispatched { work, ..saved }, seen),
            work == Work::Steer
        );
    }
    for holder in other_holders() {
        assert!(!steering_command(Dispatched { holder, ..saved }, seen));
    }
    for other in [
        Dispatched {
            response: Some("response-a"),
            ..saved
        },
        Dispatched {
            operation: 10,
            ..saved
        },
        Dispatched {
            turn: 9,
            target_turn: Some(9),
            ..saved
        },
        Dispatched {
            target_turn: None,
            ..saved
        },
        Dispatched {
            target_turn: Some(6),
            ..saved
        },
        Dispatched {
            claimed_command: "command-b",
            ..saved
        },
        Dispatched {
            claimed_agent: "agent-b",
            ..saved
        },
        Dispatched {
            fenced_at: "time-b",
            ..saved
        },
    ] {
        assert!(!steering_command(other, seen), "{other:?}");
    }
}

#[test]
fn a_dropped_phase_is_silent_but_the_whole_read() {
    for phase in ["retained_command_lookup", "", "totals", "Total"] {
        assert!(logs_phase(true, phase));
        assert!(!logs_phase(false, phase));
    }
    assert!(logs_phase(true, "total"));
    assert!(logs_phase(false, "total"));
}

#[test]
fn a_correlation_value_is_lower_hex() {
    let value = "0123456789abcdef".repeat(4);
    assert!(observation_hash(value.as_bytes()));
    assert!(!observation_hash(&value.as_bytes()[1..]));
    assert!(!observation_hash(format!("{value}0").as_bytes()));
    assert!(!observation_hash(b""));
    for byte in 0..=u8::MAX {
        for at in [0, 31, 63] {
            let mut bytes = value.clone().into_bytes();
            bytes[at] = byte;
            assert_eq!(
                observation_hash(&bytes),
                matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
                "{byte} at {at}"
            );
        }
    }
}

#[test]
fn only_the_current_binding_reads() {
    assert!(event_context_binding("binding-a", Some("binding-a")));
    assert!(!event_context_binding("binding-a", Some("binding-b")));
    assert!(!event_context_binding("binding-a", None));
}

#[test]
fn a_payload_belongs_to_one_event() {
    for payload in [None, Some(7)] {
        for retained in [None, Some("event-b")] {
            assert_eq!(
                event_context_payload("event-a", retained, payload),
                RetainedEventContext::WrongEventKey
            );
        }
    }
    assert_eq!(
        event_context_payload("event-a", Some("event-a"), Some(7)),
        RetainedEventContext::Found(7)
    );
    assert_eq!(
        event_context_payload::<u8>("event-a", Some("event-a"), None),
        RetainedEventContext::MissingPayload
    );
}

#[test]
fn a_final_refusal_wins() {
    for read in [Ok(Some(7)), Ok(None), Err("read")] {
        assert_eq!(
            event_context_legacy_release(read, Err("fence")),
            Err("fence")
        );
        assert_eq!(event_context_legacy_release(read, Ok(())), read);
    }
}
