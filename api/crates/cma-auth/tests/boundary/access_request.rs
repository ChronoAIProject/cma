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
