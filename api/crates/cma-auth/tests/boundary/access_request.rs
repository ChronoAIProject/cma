use cma_auth::access_request::*;
use cma_auth::person_access::{
    AccountState, AfterFetch, Caller, FetchAnswer, Operation, Renewal, StoredAccess,
};

#[test]
fn forwarded_evidence_precedes_acquisition_and_a_winner_precedes_guidance() {
    use RequestEvent::*;
    use RequestStep::*;
    assert_eq!(
        request_step(Proxy {
            stored: StoredAccess::Absent,
            person: false,
            session: false,
            turn: false,
            waiting: false,
            forwarded: true
        }),
        CheckKey
    );
    assert_eq!(request_step(Key(None)), Propagate);
    assert_eq!(request_step(Key(Some(true))), As(Caller::OwnKey));
    assert_eq!(
        request_step(Guidance {
            operation: Operation::Create,
            winner: true,
            link: true
        }),
        UseWinner
    );
    for operation in [
        Operation::Create,
        Operation::Message,
        Operation::WaitingRead,
    ] {
        let poll = operation == Operation::WaitingRead;
        for has_id in [false, true] {
            let event = Begin {
                operation,
                caller: Caller::Person,
                stored: StoredAccess::Absent,
                verified: "owner",
                requested: "owner",
                row_subject: None,
                has_id,
            };
            assert_eq!(
                request_step(event),
                if !poll {
                    ReadMark
                } else if has_id {
                    CheckWaiting
                } else {
                    Skip
                }
            );
        }
        assert_eq!(
            request_step(Mark(operation, AccountState::Open)),
            CheckStanding
        );
        assert_eq!(
            request_step(Standing(operation, AccountState::Closed)),
            Closed
        );
        assert_eq!(
            request_step(Standing(operation, AccountState::Unread)),
            if poll { Skip } else { StandingFailure }
        );
        assert_eq!(
            request_step(Standing(operation, AccountState::Open)),
            ReadOffer
        );
        assert_eq!(request_step(Offered(false)), Skip);
        assert_eq!(request_step(Offered(true)), Fetch);
        for (answer, expected) in [
            (FetchAnswer::ConsentNeeded, AfterFetch::AskConsent),
            (FetchAnswer::PersonNeeded, AfterFetch::NeedPerson),
        ] {
            assert_eq!(
                request_step(Reply(operation, answer)),
                After(if poll { AfterFetch::Continue } else { expected })
            );
        }
        for (winner, link, expected) in [
            (true, true, UseWinner),
            (true, false, UseWinner),
            (false, true, NameServices),
            (false, false, Refuse),
        ] {
            assert_eq!(
                request_step(Guidance {
                    operation,
                    winner,
                    link
                }),
                if poll { Skip } else { expected }
            );
        }
        assert_eq!(
            request_step(Published {
                operation,
                success: true,
                same_handle: true
            }),
            Adopt {
                queue: true,
                replace: !poll
            }
        );
    }
}

#[test]
fn a_press_checks_its_headers_before_mode_and_renews_once() {
    use PressAction::*;
    use PressEvent::*;
    for (proof_required, identity, resource, expected) in [
        (false, true, true, Deny),
        (false, false, false, Deny),
        (true, true, false, Deny),
        (false, true, false, ReadCredential),
    ] {
        assert_eq!(
            press_action(Headers {
                proof_required,
                identity,
                resource
            }),
            expected
        );
    }
    for (token, verifier, expected) in [
        (false, true, Deny),
        (true, false, Deny),
        (true, true, CheckProvider),
    ] {
        assert_eq!(press_action(Credential { token, verifier }), expected);
    }
    assert_eq!(press_action(Provider(false)), Unavailable);
    assert_eq!(press_action(Provider(true)), ReadOffer);
    assert_eq!(press_action(Off(true)), Unavailable);
    assert_eq!(press_action(Off(false)), EmptyBody(2));
    for (failed, subject, valid, expected) in [
        (true, None, false, Unavailable),
        (false, None, false, Check),
        (false, Some("owner"), true, Check),
        (false, Some("other"), true, Unavailable),
        (false, Some("owner"), false, Unavailable),
    ] {
        assert_eq!(
            press_action(Row {
                failed,
                owner: "owner",
                subject,
                valid
            }),
            expected
        );
    }
    assert_eq!(press_action(Body(None)), InvalidBody);
    assert_eq!(press_action(Body(Some(0))), Verify);
    assert_eq!(press_action(Body(Some(1))), InvalidBody);
    for attempted in [false, true] {
        let event = Access {
            off: false,
            token: Some((true, true)),
            renewal: Some(Renewal::SignIn),
            attempted,
        };
        assert_eq!(press_action(event), if attempted { Wake } else { Renew });
    }
    assert_eq!(
        press_action(Published {
            token: Some((true, true)),
            same_handle: false
        }),
        Wake
    );
    assert_eq!(
        press_action(Published {
            token: Some((true, true)),
            same_handle: true
        }),
        QueueRenewal
    );
    assert_eq!(press_action(Proof(false)), Deny);
}

#[test]
fn only_a_personal_bearer_needs_claims_and_only_the_matching_owner_can_refresh() {
    use RequestEvent::*;
    use RequestStep::*;
    for (agent_key, agent_origin, personal, expected) in [
        (true, false, None, As(Caller::Agent)),
        (false, true, None, As(Caller::Agent)),
        (false, false, None, CheckPersonal),
        (false, false, Some(false), Skip),
        (false, false, Some(true), As(Caller::Person)),
    ] {
        assert_eq!(
            request_step(Bearer {
                token: true,
                agent_key,
                agent_origin,
                personal
            }),
            expected
        );
    }
    for (requested, row_subject, renew, begin) in [
        ("owner", Some("owner"), Refresh, ReadMark),
        ("other", Some("owner"), ReadOffer, Skip),
        ("owner", Some("other"), ReadOffer, Skip),
        ("owner", None, ReadOffer, ReadMark),
    ] {
        let operation = Operation::Create;
        assert_eq!(
            request_step(Owner {
                operation,
                read_failed: false,
                verified: "owner",
                requested,
                row_subject,
                renewal: row_subject.map(|_| Renewal::Handle)
            }),
            renew
        );
        assert_eq!(
            request_step(Begin {
                operation,
                caller: Caller::Person,
                stored: StoredAccess::UsedUp,
                verified: "owner",
                requested,
                row_subject,
                has_id: false
            }),
            begin
        );
    }
    assert_eq!(request_step(Refreshed(false)), Unavailable);
    assert_eq!(request_step(Refreshed(true)), ReadOffer);
}

#[test]
fn only_the_exact_waiting_row_for_one_service_allows_the_mark() {
    let permits = |row| waiting_evidence("id", "owner", "waiting", "service", row);
    assert!(!permits(None));
    assert_eq!(request_step(RequestEvent::Waiting(None)), RequestStep::Skip);
    for id in ["id", "ID"] {
        for owner in ["owner", "owner "] {
            for status in ["waiting", "resumed"] {
                let row = WaitingRow {
                    id,
                    owner,
                    status,
                    connection: None,
                };
                assert!(!permits(Some(row)));
                for names in [
                    vec![],
                    vec!["other"],
                    vec!["service"],
                    vec!["service", "other"],
                    vec!["other", "service"],
                    vec!["service", "service"],
                ] {
                    let services: Vec<_> = names.iter().map(|s| s.to_string()).collect();
                    for repository_access in [false, true] {
                        for repository_scope_repair in [false, true] {
                            let connection = Some(WaitingConnection {
                                services: &services,
                                repository_access,
                                repository_scope_repair,
                            });
                            let allowed = waiting_evidence(
                                "id",
                                "owner",
                                "waiting",
                                "service",
                                Some(WaitingRow { connection, ..row }),
                            );
                            let expected = (id, owner, status) == ("id", "owner", "waiting")
                                && names == ["service"]
                                && !repository_access
                                && !repository_scope_repair;
                            assert_eq!(allowed, expected);
                            assert_eq!(
                                request_step(RequestEvent::Waiting(Some(allowed))),
                                if expected {
                                    RequestStep::ReadMark
                                } else {
                                    RequestStep::Skip
                                }
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn bearer_length_header_and_claims_determine_the_next_step() {
    use cma_auth::credential_claims::{
        bearer_step, BearerInput::*, BearerStep::*, BearerUse::*, JwtClaims, TokenType::*,
    };
    for length in [0, 65535, 65536, 65537, usize::MAX] {
        for usage in [Ambient, Personal] {
            let fits = length <= 65536;
            let ambient = matches!(usage, Ambient);
            assert_eq!(
                bearer_step(length, usage, Unsplit),
                if fits { Split } else { Refuse }
            );
            assert_eq!(
                bearer_step(length, usage, Opaque),
                if fits { Verify } else { Refuse }
            );
            for request_proof in [false, true] {
                let readable = fits && !request_proof;
                let before = Jwt {
                    request_proof,
                    claims: None,
                };
                assert_eq!(
                    bearer_step(length, usage, before),
                    if readable { Decode } else { Refuse }
                );
                let unread = Jwt {
                    request_proof,
                    claims: Some(None),
                };
                assert_eq!(
                    bearer_step(length, usage, unread),
                    if readable && ambient { Verify } else { Refuse }
                );
                for token_type in [Other, Access, RestrictedAmbient] {
                    for restricted in 0..4096 {
                        let claims = JwtClaims {
                            token_type,
                            restricted,
                        };
                        let decoded = Jwt {
                            request_proof,
                            claims: Some(Some(&claims)),
                        };
                        let mask = if ambient { 0xff } else { 0x7ff };
                        let allowed =
                            readable && token_type != RestrictedAmbient && restricted & mask == 0;
                        assert_eq!(
                            bearer_step(length, usage, decoded),
                            if allowed { Verify } else { Refuse }
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn only_a_direct_signed_person_can_enter_proxy_and_press() {
    use cma_auth::credential_claims::{signed_person, SignedPrincipal};
    for kind in [
        None,
        Some("person"),
        Some("agent"),
        Some("unknown"),
        Some("Person"),
    ] {
        for owner in [None, Some("owner"), Some("other")] {
            for fields in 0..16 {
                let person = signed_person(SignedPrincipal {
                    kind,
                    subject: "owner",
                    owner,
                    has_key: fields & 1 != 0,
                    has_agent: fields & 2 != 0,
                    has_owner_turn: fields & 4 != 0,
                    has_organization: fields & 8 != 0,
                });
                let allowed = kind == Some("person") && owner != Some("other") && fields == 0;
                assert_eq!(person, allowed, "{kind:?} {owner:?} {fields}");
                let poll = request_step(RequestEvent::Proxy {
                    stored: StoredAccess::Absent,
                    person,
                    session: true,
                    turn: fields & 4 != 0,
                    waiting: true,
                    forwarded: false,
                });
                assert_eq!(
                    poll,
                    if allowed {
                        RequestStep::As(Caller::Person)
                    } else {
                        RequestStep::Skip
                    }
                );
                let press = press_action(PressEvent::Identity {
                    rejected: false,
                    verified: true,
                    person,
                    session: true,
                });
                assert_eq!(
                    press,
                    if allowed {
                        PressAction::Check
                    } else {
                        PressAction::Deny
                    }
                );
            }
        }
    }
}
