use cma_auth::access_request::*;
use cma_auth::person_access::{AccountState, Caller, Operation, StoredAccess};

#[test]
fn forwarded_evidence_precedes_acquisition_and_a_winner_precedes_guidance() {
    use RequestEvent::*;
    use RequestStep::*;
    assert_eq!(
        request_step(Proxy {
            working: false,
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
                same_person: true,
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
            request_step(Standing(operation, AccountState::Closed, false)),
            Closed
        );
        assert_eq!(
            request_step(Standing(operation, AccountState::Open, false)),
            Skip
        );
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
    assert_eq!(
        press_action(Headers {
            unverified: false,
            resource: true,
            token: true,
            verifier: true,
            provider: false,
            off: true
        }),
        Deny
    );
    assert_eq!(press_action(Body(None)), InvalidBody);
    assert_eq!(press_action(Body(Some(0))), Verify);
    assert_eq!(press_action(Body(Some(1))), InvalidBody);
    for attempted in [false, true] {
        let event = Access {
            off: false,
            working: true,
            renewable: true,
            attempted,
        };
        assert_eq!(press_action(event), if attempted { Wake } else { Renew });
    }
    assert_eq!(
        press_action(Published {
            usable: true,
            same_handle: false
        }),
        Wake
    );
    assert_eq!(
        press_action(Published {
            usable: true,
            same_handle: true
        }),
        QueueRenewal
    );
    assert_eq!(press_action(Proof(false)), Deny);
}
