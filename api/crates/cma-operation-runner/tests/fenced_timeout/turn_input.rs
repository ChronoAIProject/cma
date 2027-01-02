use cma_operation_runner::fenced_timeout::turn_input_rules::*;

#[test]
fn settings_authority_precedes_execution_and_personal() {
    assert_eq!(
        turn_authority_source(Some(7), Some(9)),
        TurnAuthoritySource::Settings(7),
    );
    assert_eq!(
        turn_authority_source(None::<u8>, Some(9)),
        TurnAuthoritySource::Execution(9),
    );
    assert_eq!(
        turn_authority_source(None::<u8>, None::<u16>),
        TurnAuthoritySource::Personal,
    );
}

#[test]
fn authority_keeps_every_grant_and_the_original_settings_error() {
    let retained = TurnInputCaller {
        subject: "actor",
        grants: &[1, 4],
    };
    for (actual, allowed) in [
        (retained, true),
        (
            TurnInputCaller {
                grants: &[1],
                ..retained
            },
            false,
        ),
        (
            TurnInputCaller {
                grants: &[1, 5],
                ..retained
            },
            false,
        ),
        (
            TurnInputCaller {
                subject: "other",
                ..retained
            },
            false,
        ),
    ] {
        assert_eq!(
            turn_input_permission::<u8>(TurnInputAuthority::ExecutionCaller(retained, actual)),
            if allowed {
                TurnInputPermission::CheckExecution
            } else {
                TurnInputPermission::Forbidden
            },
        );
        assert_eq!(
            turn_input_permission::<u8>(TurnInputAuthority::SettingsCaller(retained, actual)),
            if allowed {
                TurnInputPermission::CheckSettings
            } else {
                TurnInputPermission::Forbidden
            },
        );
    }
    assert_eq!(
        turn_input_permission(TurnInputAuthority::SettingsFence(Err("revalidation"))),
        TurnInputPermission::SettingsError("revalidation"),
    );
    assert_eq!(
        turn_input_permission::<u8>(TurnInputAuthority::ExecutionFence(false)),
        TurnInputPermission::Forbidden,
    );
    assert_eq!(
        turn_input_permission::<u8>(TurnInputAuthority::Personal(true)),
        TurnInputPermission::Accept,
    );
}

#[test]
fn input_routes_keep_original_payloads_and_refusal_order() {
    type Read = TurnInputObservation<&'static str, u8, u16, u32, &'static str>;
    type Action = TurnInputAction<&'static str, u8, u16, u32, &'static str>;
    assert_eq!(
        turn_input_route(Read::Entry {
            external_event: true,
            durable_execution: false
        }),
        Action::ExternalRequiresExecution,
    );
    assert_eq!(
        turn_input_route(Read::Entry {
            external_event: true,
            durable_execution: true
        }),
        Action::Canonicalize,
    );
    let read = |held| Read::Canonical {
        command: Ok(TurnCanonicalInput::Message(
            "input",
            TurnInputOrder::Linear(Some(14)),
            3,
            Some(5),
        )),
        held,
    };
    assert_eq!(turn_input_route(read(false)), Action::TaskRequiresClaim);
    assert_eq!(
        turn_input_route(read(true)),
        Action::ReadMessageText("input", TurnInputOrder::Linear(Some(14)), 3, Some(5)),
    );
    for (order, expected) in [
        (
            TurnInputOrder::Append,
            Action::Message("exact".into(), 3, Some(5)),
        ),
        (
            TurnInputOrder::InterruptAfter(9),
            Action::Message("exact".into(), 3, Some(5)),
        ),
        (
            TurnInputOrder::Linear(Some(14)),
            Action::Linear("exact".into(), Some(14), 3, Some(5)),
        ),
        (
            TurnInputOrder::Conditional(14),
            Action::ConditionalRequiresAdmission,
        ),
    ] {
        assert_eq!(
            turn_input_route(Read::MessageText {
                text: Ok("exact".into()),
                order,
                metadata: 3,
                task: Some(5)
            }),
            expected
        );
        assert_eq!(
            turn_input_route(Read::MessageText {
                text: Err("bad text"),
                order,
                metadata: 3,
                task: Some(5)
            }),
            Action::Error("bad text")
        );
    }
    assert_eq!(
        turn_input_route(Read::Canonical {
            command: Err("bad canonical"),
            held: false
        }),
        Action::Error("bad canonical"),
    );
    assert_eq!(
        turn_input_route(Read::Canonical {
            command: Ok(TurnCanonicalInput::Approval("approval".into(), 7)),
            held: false
        }),
        Action::Approval("approval".into(), 7),
    );
}

#[test]
fn owned_agent_checks_identity_before_personal_access_and_stop() {
    type Read = TurnOwnedObservation<u8, u16, u32, &'static str>;
    type Action = TurnOwnedAction<u8, u16, u32, &'static str>;
    let read = |id: &str, stopping| TurnAgentIdentity {
        id: id.into(),
        stopping,
        status: 5,
    };
    assert_eq!(
        turn_owned_agent("agent", Read::Scoped(Err("store"))),
        Action::Refused(TurnOwnedRefusal::Read("store")),
    );
    assert_eq!(
        turn_owned_agent(
            "agent",
            Read::Personal(Ok(Some((read("foreign", true), 7))))
        ),
        Action::Refused(TurnOwnedRefusal::NotFound),
    );
    assert_eq!(
        turn_owned_agent("agent", Read::Personal(Ok(Some((read("agent", true), 7))))),
        Action::CheckPersonal(read("agent", true), 7),
    );
    for (allowed, stopping, expected) in [
        (false, true, Action::Refused(TurnOwnedRefusal::NotFound)),
        (true, true, Action::Refused(TurnOwnedRefusal::Stopping(5))),
        (true, false, Action::Ready(7, None)),
    ] {
        assert_eq!(
            turn_owned_agent(
                "agent",
                Read::PersonalAccess {
                    identity: read("agent", stopping),
                    agent: 7,
                    allowed
                }
            ),
            expected,
        );
    }
    assert_eq!(
        turn_owned_agent(
            "agent",
            Read::Scoped(Ok((Some((read("agent", false), 7)), 9)))
        ),
        Action::Ready(7, Some(9)),
    );
}
