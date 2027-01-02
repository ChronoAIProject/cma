use cma_auth::access_gap::{KeyObservation as Seen, *};

#[test]
fn only_one_renewal_before_reservation() {
    for enabled in [false, true] {
        for renewed in [false, true] {
            assert_eq!(
                key_step(enabled, None, renewed),
                if enabled {
                    KeyStep::Wait
                } else {
                    KeyStep::Existing
                }
            );
            for status in [0, 200, 400, 401, 402, 403, 404, 429, 500, u16::MAX] {
                let expected = match (enabled, status, renewed) {
                    (true, 401, false) => KeyStep::Renew,
                    (true, 401, true) => KeyStep::Wait,
                    _ => KeyStep::Existing,
                };
                assert_eq!(key_step(enabled, Some(status), renewed), expected);
            }
        }
    }
}

#[test]
fn press_requires_a_person_and_session() {
    for mask in 0..64 {
        let [person, session, enabled, working, renewable, attempted] =
            [1, 2, 4, 8, 16, 32].map(|bit| mask & bit != 0);
        let expected = match (person && session, enabled, renewable && !attempted, working) {
            (false, _, _, _) => PressStep::Refuse,
            (_, false, _, _) => PressStep::Unavailable,
            (_, _, true, _) => PressStep::Renew,
            (_, _, _, false) => PressStep::Fetch,
            _ => PressStep::Wake,
        };
        assert_eq!(
            press_step(person, session, enabled, working, renewable, attempted),
            expected
        );
    }
}

#[test]
fn only_a_waiting_deadline_times_out() {
    for waiting in [false, true] {
        for missing in [false, true] {
            for deadline in [false, true] {
                let expected = match (waiting, missing, deadline) {
                    (_, true, _) => AccessEnd::MissingService,
                    (true, false, true) => AccessEnd::TimedOut,
                    _ => AccessEnd::Ordinary,
                };
                assert_eq!(access_end(waiting, missing, deadline), expected);
            }
        }
    }
}

#[test]
fn only_one_generation_of_the_same_handle() {
    for mask in 0..8 {
        let [owner, incarnation, handle] = [1, 2, 4].map(|bit| mask & bit != 0);
        for before in [0_u64, 1, 3, u64::MAX - 1, u64::MAX] {
            for after in [0, 1, 2, 3, 4, 5, u64::MAX - 1, u64::MAX] {
                assert_eq!(
                    recheck_handle(owner, incarnation, handle, before, after),
                    mask == 7 && before.checked_add(1) == Some(after)
                );
            }
        }
    }
}

#[test]
fn only_the_exact_missing_input_answer_confirms_an_offer() {
    use BindingOffer::*;
    for code in [
        None,
        Some(""),
        Some("invalid_request"),
        Some("exchange_not_allowed"),
        Some("INVALID_REQUEST"),
        Some("invalid_request "),
        Some("invalid_proof"),
    ] {
        assert_eq!(binding_offer(None, code), Fault);
        for status in [
            0,
            200,
            201,
            400,
            401,
            403,
            404,
            405,
            409,
            428,
            429,
            430,
            499,
            500,
            503,
            599,
            600,
            u16::MAX,
        ] {
            let expected = match (status, code) {
                (400, Some("invalid_request")) => Offered,
                (429 | 500..=599, _) => Fault,
                _ => Off,
            };
            assert_eq!(binding_offer(Some(status), code), expected);
        }
    }
}

#[test]
fn a_live_successor_saves_only_provisional_consent() {
    use KeyAction::*;
    let off_after_renewal = |original, live| {
        key_access(KeyObservation::Renewed {
            off: true,
            original,
            live,
            confirmed: false,
        })
    };
    assert_eq!(off_after_renewal(true, true), KeepFailure);
    assert_eq!(off_after_renewal(true, false), KeepFailure);
    assert_eq!(off_after_renewal(false, false), MissingAuthority);
    // MissingConsent was provisional. There is no issuer failure to restore.
    assert_eq!(off_after_renewal(false, true), RetryPreparation);
}

#[test]
fn only_a_confirmed_lifecycle_read_can_wait_or_renew() {
    use KeyAction::*;
    for usage in [
        KeyUse::Create,
        KeyUse::Revive,
        KeyUse::Maintenance,
        KeyUse::Legacy,
    ] {
        let lifecycle = matches!(usage, KeyUse::Create | KeyUse::Revive);
        let maintenance = usage == KeyUse::Maintenance;
        assert_eq!(
            key_access(Seen::Owner(usage)),
            if maintenance {
                MaintenanceOwner
            } else {
                PreparationOwner
            }
        );
        assert_eq!(
            key_access(Seen::Token {
                usage,
                present: false
            }),
            ConfirmOffer
        );
        assert_eq!(
            key_access(Seen::Token {
                usage,
                present: true
            }),
            if usage == KeyUse::Legacy {
                Prepare
            } else {
                Fingerprint
            }
        );
        for auth in [true, false] {
            assert_eq!(
                key_access(Seen::Review { usage, auth }),
                if auth && usage == KeyUse::Revive {
                    ReviewConsent
                } else {
                    Prepare
                }
            );
            assert_eq!(
                key_access(Seen::Offer { usage, auth }),
                if auth && lifecycle { CheckSwitch } else { Off }
            );
        }
        for offered in [true, false] {
            for renewed in [true, false] {
                let decide = |problem, selected| {
                    key_access(Seen::Failure {
                        usage,
                        problem,
                        offered,
                        renewed,
                        selected,
                    })
                };
                let enabled = lifecycle && offered;
                assert_eq!(
                    decide(KeyFailure::MissingConsent, false),
                    if enabled && !renewed {
                        Renew
                    } else {
                        KeepFailure
                    }
                );
                assert_eq!(
                    decide(KeyFailure::Service, true),
                    if enabled { CheckScope } else { KeepFailure }
                );
                assert_eq!(decide(KeyFailure::Service, false), KeepFailure);
                assert_eq!(
                    decide(KeyFailure::Refused(401), true),
                    if lifecycle { Unauthorized } else { KeepFailure }
                );
                assert_eq!(decide(KeyFailure::Refused(403), true), KeepFailure);
                assert_eq!(decide(KeyFailure::Other, false), KeepFailure);
            }
        }
    }
    assert_eq!(key_access(Seen::Consent { missing: true }), KeepFailure);
    assert_eq!(key_access(Seen::Consent { missing: false }), Prepare);
    assert_eq!(key_access(Seen::Scope(Some(401))), Unauthorized);
    for status in [None, Some(400), Some(403), Some(429), Some(503)] {
        assert_eq!(key_access(Seen::Scope(status)), KeepFailure);
    }
    assert_eq!(key_access(Seen::Unauthorized { confirmed: true }), Offered);
    assert_eq!(
        key_access(Seen::Unauthorized { confirmed: false }),
        ConfirmOffer
    );
    assert_eq!(key_access(Seen::Finish { expired: true }), RequireScope);
    assert_eq!(key_access(Seen::Finish { expired: false }), Ready);
}

#[test]
fn a_probe_is_evidence_only_after_a_matched_write() {
    use KeyAction::*;
    assert_eq!(key_access(Seen::Switch { off: true }), Off);
    assert_eq!(key_access(Seen::Switch { off: false }), ReadReceipt);
    assert_eq!(key_access(Seen::Receipt(None)), Unavailable);
    assert_eq!(key_access(Seen::Receipt(Some(false))), Probe);
    assert_eq!(key_access(Seen::Receipt(Some(true))), Offered);
    assert_eq!(key_access(Seen::Probe(BindingOffer::Fault)), Unavailable);
    assert_eq!(key_access(Seen::Probe(BindingOffer::Off)), Off);
    assert_eq!(key_access(Seen::Probe(BindingOffer::Offered)), Remember);
    assert_eq!(key_access(Seen::Remembered(Some(true))), Offered);
    assert_eq!(key_access(Seen::Remembered(Some(false))), Unavailable);
    assert_eq!(key_access(Seen::Remembered(None)), Unavailable);
    for count in [0, 1, 2, u64::MAX] {
        assert_eq!(
            key_access(Seen::Matched { count }),
            if count == 1 { Saved } else { Ignore }
        );
    }
    for confirmed in [false, true] {
        for original in [false, true] {
            let after = |live| {
                key_access(Seen::Renewed {
                    off: false,
                    original,
                    live,
                    confirmed,
                })
            };
            assert_eq!(after(true), RetryPreparation);
            assert_eq!(after(false), if confirmed { Wait } else { ConfirmOffer });
        }
    }
}

#[test]
fn only_a_verified_selection_can_supply_repository_scope() {
    use KeyAction::*;
    let select = |effective, broker, initial| {
        key_access(Seen::Selection {
            effective,
            initial,
            github: "api-github",
            broker,
        })
    };
    for need in [
        None,
        Some(RepositoryNeed::PrivateRead),
        Some(RepositoryNeed::PublicWrite),
    ] {
        let initial = need.map(|n| ("api-github", "first", n));
        let same = Some(("api-github", "first"));
        let next = Some(("api-github", "next"));
        let other = need.map(|n| ("other", "first", n));
        assert_eq!(select(None, false, initial), Prepare);
        assert_eq!(select(None, true, initial), Prepare);
        assert_eq!(
            select(Some(("other", "first")), false, initial),
            Unsupported
        );
        assert_eq!(select(same, false, initial), Unavailable);
        assert_eq!(select(same, true, initial), Verify(need));
        assert_eq!(select(next, true, initial), Verify(None));
        assert_eq!(select(same, true, other), Verify(None));
    }
    for (refused, absent) in [(true, false), (false, true), (false, false)] {
        assert_eq!(
            key_access(Seen::Broker { refused, absent }),
            if refused || absent {
                ServiceNotGranted
            } else {
                Unavailable
            }
        );
    }
    for attached in [true, false] {
        assert_eq!(
            key_access(Seen::Route {
                valid: true,
                attached
            }),
            Ready
        );
        assert_eq!(
            key_access(Seen::Route {
                valid: false,
                attached
            }),
            if attached {
                InvalidRepository
            } else {
                InvalidRoute
            }
        );
    }
}

#[test]
fn a_receipt_belongs_to_the_active_operation_and_original_fence() {
    use KeyAction::*;
    for recorded in [None, Some("next"), Some("current")] {
        let expected = if recorded == Some("current") {
            Current
        } else {
            Ignore
        };
        for origin in [None, Some("2"), Some("1")] {
            assert_eq!(
                key_access(Seen::Identity {
                    operation: "current",
                    origin: "1",
                    recorded_operation: recorded,
                    recorded_origin: origin,
                }),
                if origin == Some("1") {
                    expected
                } else {
                    Ignore
                }
            );
        }
    }
    for state in [
        None,
        Some("waiting"),
        Some("offered"),
        Some("missing"),
        Some("reserved"),
        Some("other"),
    ] {
        assert_eq!(
            key_access(Seen::Confirmation { state }),
            if matches!(state, Some("offered" | "waiting")) {
                Offered
            } else {
                Off
            }
        );
        for revive in [true, false] {
            let decide = |guidance, deadline| {
                key_access(Seen::Outcome {
                    state,
                    revive,
                    guidance,
                    deadline,
                })
            };
            if revive && state == Some("missing") {
                assert_eq!(decide(None, true), ReadGuidance);
                assert_eq!(decide(Some(true), true), End(AccessEnd::MissingService));
                assert_eq!(decide(Some(false), true), End(AccessEnd::Ordinary));
            } else {
                assert_eq!(decide(None, false), End(AccessEnd::Ordinary));
                assert_eq!(
                    decide(Some(true), true),
                    End(if state == Some("waiting") {
                        AccessEnd::TimedOut
                    } else {
                        AccessEnd::Ordinary
                    })
                );
            }
        }
    }
    for class in [
        None,
        Some("sandbox_create_timeout"),
        Some("sandbox_create_access_timeout_extra"),
        Some("sandbox_create_access_timeout"),
    ] {
        assert_eq!(
            key_access(Seen::Parent { class }),
            End(if class == Some("sandbox_create_access_timeout") {
                AccessEnd::TimedOut
            } else {
                AccessEnd::Ordinary
            })
        );
    }
}

#[test]
fn waiting_and_reservation_take_precedence_over_later_probes() {
    use KeyAction::*;
    for (operation, status) in [
        (KeyOperation::Revive, "reviving"),
        (KeyOperation::Provision, "provisioning"),
        (KeyOperation::ClaimPrepared, "provisioning"),
    ] {
        for (offered, missing, state) in [
            (false, false, "waiting"),
            (true, false, "offered"),
            (false, true, "missing"),
        ] {
            let write = key_access(Seen::Write {
                operation,
                offered,
                missing,
            });
            if missing && status != "reviving" {
                assert_eq!(write, Ignore);
            } else {
                assert_eq!(
                    write,
                    Record {
                        status,
                        state,
                        before: "$lt",
                        reserved: "reserved",
                        protected: offered.then_some("waiting"),
                        require_lease: true
                    }
                );
            }
        }
        assert_eq!(
            key_access(Seen::Write {
                operation,
                offered: true,
                missing: true
            }),
            Ignore
        );
    }
    assert_eq!(
        key_access(Seen::Write {
            operation: KeyOperation::Other,
            offered: false,
            missing: false
        }),
        Ignore
    );
    for failure in [ReviveFailure::Missing, ReviveFailure::Waiting] {
        let settle = |write| key_access(Seen::Revive { failure, write });
        assert_eq!(settle(None), Note);
        assert_eq!(settle(Some(None)), RetryAfter(1));
        assert_eq!(settle(Some(Some(false))), LostClaim);
        assert_eq!(
            settle(Some(Some(true))),
            if matches!(failure, ReviveFailure::Missing) {
                Fatal
            } else {
                RetryAfter(1)
            }
        );
    }
    for (failure, expected) in [
        (ReviveFailure::Uncertain, RetryAfter(1)),
        (ReviveFailure::Unavailable, RetryAfter(1)),
        (ReviveFailure::Other, Fatal),
    ] {
        let before_write = key_access(Seen::Revive {
            failure,
            write: None,
        });
        assert_eq!(before_write, expected);
    }
}
