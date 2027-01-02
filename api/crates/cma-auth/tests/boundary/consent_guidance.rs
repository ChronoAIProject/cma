use cma_auth::{
    consent_guidance::*,
    person_access::{AfterFetch, Operation},
};

#[test]
fn pending_guidance_consumes_one_read() {
    assert_eq!(refusal_step(false, None), RefusalStep::TakeRefusal);
    assert_eq!(refusal_step(true, None), RefusalStep::ReadNames);
    assert_eq!(refusal_step(true, Some(0)), RefusalStep::Base);
    assert_eq!(refusal_step(true, Some(1)), RefusalStep::Named);
}

#[test]
fn links_are_bounded_and_stored_links_must_match_the_receipt() {
    use LinkAction::*;
    use LinkRequest::*;
    let good = Destination {
        control: false,
        whitespace: false,
        https: true,
        host: true,
        username: false,
        password: false,
    };
    let names = Names {
        count: 40,
        blank: false,
        control: false,
    };
    assert_eq!(
        consent_destination(None, LinkRequest::Parse { bytes: 2048 }),
        LinkAction::Parse
    );
    assert_eq!(
        consent_destination(None, LinkRequest::Parse { bytes: 2049 }),
        Discard
    );
    assert_eq!(consent_destination(Some(good), Provider), Use);
    assert_eq!(
        consent_destination(Some(good), Application { client: true }),
        Build
    );
    assert_eq!(
        consent_destination(Some(good), Application { client: false }),
        Discard
    );
    assert_eq!(
        consent_destination(Some(good), Named { names }),
        ReplaceServices
    );
    for bad in [
        Names { count: 0, ..names },
        Names { count: 41, ..names },
        Names {
            blank: true,
            ..names
        },
        Names {
            control: true,
            ..names
        },
    ] {
        assert_eq!(
            consent_destination(Some(good), Named { names: bad }),
            Discard
        );
    }
    let stored =
        |url, names, current, missing, increasing, path, fragment, ordered, apps, pairs| {
            consent_destination(
                url,
                Stored {
                    current,
                    missing,
                    names,
                    increasing,
                    path,
                    fragment,
                    ordered,
                    apps,
                    pairs,
                },
            )
        };
    let exact = |url| stored(url, names, true, true, true, true, false, true, 1, 41);
    assert_eq!(exact(Some(good)), Use);
    assert_eq!(exact(None), NamesOnly);
    let space = Destination {
        whitespace: true,
        ..good
    };
    assert_eq!(consent_destination(Some(space), Provider), Discard);
    assert_eq!(exact(Some(space)), Use);
    for url in [
        Destination {
            control: true,
            ..good
        },
        Destination {
            https: false,
            ..good
        },
        Destination {
            host: false,
            ..good
        },
        Destination {
            username: true,
            ..good
        },
        Destination {
            password: true,
            ..good
        },
    ] {
        assert_eq!(consent_destination(Some(url), Provider), Discard);
        assert_eq!(exact(Some(url)), NamesOnly);
    }
    for (current, missing, increasing) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        assert_eq!(
            stored(
                Some(good),
                names,
                current,
                missing,
                increasing,
                true,
                false,
                true,
                1,
                41
            ),
            Discard
        );
    }
    for (path, fragment, ordered, apps, pairs) in [
        (false, false, true, 1, 41),
        (true, true, true, 1, 41),
        (true, false, false, 1, 41),
        (true, false, true, 2, 41),
        (true, false, true, 1, 42),
    ] {
        assert_eq!(
            stored(
                Some(good),
                names,
                true,
                true,
                true,
                path,
                fragment,
                ordered,
                apps,
                pairs
            ),
            NamesOnly
        );
    }
    assert_eq!(
        stored(
            Some(good),
            Names { count: 41, ..names },
            true,
            true,
            true,
            true,
            false,
            true,
            1,
            42
        ),
        NamesOnly
    );
}

#[test]
fn only_exact_service_and_nonempty_app_parameters_count() {
    assert_eq!(consent_parameter("service", ""), QueryField::Service);
    assert_eq!(consent_parameter("Service", "x"), QueryField::Other);
    assert_eq!(consent_parameter("app", ""), QueryField::Other);
    assert_eq!(consent_parameter("app", "x"), QueryField::Application);
}

#[test]
fn a_person_performs_the_original_work_once() {
    use Instruction::*;
    for (operation, linked, expected) in [
        (Operation::Create, true, AgreeAndCreate),
        (Operation::Create, false, Create),
        (Operation::Message, true, AgreeAndSend),
        (Operation::Message, false, Send),
    ] {
        let reason = Guidance::Initial {
            operation,
            action: AfterFetch::NeedPerson,
        };
        assert_eq!(
            consent_instructions(reason, linked, true),
            Instructions {
                action: expected,
                list_names: !linked
            }
        );
    }
    let reason = Guidance::Initial {
        operation: Operation::Message,
        action: AfterFetch::AskConsent,
    };
    assert_eq!(
        consent_instructions(reason, false, true),
        Instructions {
            action: ReviewAndRepeat,
            list_names: true
        }
    );
    assert_eq!(
        consent_instructions(reason, false, false),
        Instructions {
            action: AgreeAndRepeat,
            list_names: false
        }
    );
    assert_eq!(
        consent_instructions(reason, true, true),
        Instructions {
            action: AgreeAndRepeat,
            list_names: false
        }
    );
    assert_eq!(
        consent_instructions(Guidance::Restricted, true, true),
        Instructions {
            action: TickLink,
            list_names: true
        }
    );
    assert_eq!(
        consent_instructions(Guidance::Restricted, false, true),
        Instructions {
            action: TickManually,
            list_names: true
        }
    );
}
