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
fn stored_names_must_increase_at_every_pair() {
    let alphabet = ["", "a", "aa", "é", "中"];
    for len in 0..=5 {
        for mut index in 0..alphabet.len().pow(len) {
            let names: Vec<_> = (0..len)
                .map(|_| {
                    let name = alphabet[index % alphabet.len()];
                    index /= alphabet.len();
                    name
                })
                .collect();
            let comparisons: Vec<_> = names.windows(2).map(|pair| pair[0].cmp(pair[1])).collect();
            let increasing = stored_name_order(&comparisons);
            assert_eq!(
                increasing,
                names.windows(2).all(|p| p[0] < p[1]),
                "{names:?}"
            );
        }
    }
}

#[test]
fn links_are_bounded_and_stored_links_must_match_the_receipt() {
    use LinkAction::*;
    use LinkRequest::*;
    let good = Destination {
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
    for (current, missing, action) in [
        (true, true, ReadNames),
        (false, true, Discard),
        (true, false, Discard),
        (false, false, Discard),
    ] {
        assert_eq!(
            consent_destination(None, Receipt { current, missing }),
            action
        );
    }
    for (names, increasing, action) in [
        (names, true, ReadLink),
        (names, false, Discard),
        (Names { count: 0, ..names }, true, Discard),
        (
            Names {
                blank: true,
                ..names
            },
            true,
            Discard,
        ),
        (
            Names {
                control: true,
                ..names
            },
            true,
            Discard,
        ),
        (Names { count: 41, ..names }, true, ReadLink),
    ] {
        assert_eq!(
            consent_destination(None, Services { names, increasing }),
            action
        );
    }
    for (bytes, stored_names, action) in [
        (2048, None, CheckText),
        (2049, None, Discard),
        (2048, Some(40), CheckText),
        (2049, Some(40), NamesOnly),
        (2048, Some(41), NamesOnly),
    ] {
        assert_eq!(
            consent_destination(
                None,
                Length {
                    bytes,
                    stored_names
                }
            ),
            action
        );
    }
    for (control, whitespace, provider, stored) in [
        (false, false, Parse, Parse),
        (false, true, Discard, Parse),
        (true, false, Discard, NamesOnly),
        (true, true, Discard, NamesOnly),
    ] {
        let text = |stored| {
            consent_destination(
                None,
                Text {
                    stored,
                    control,
                    whitespace,
                },
            )
        };
        assert_eq!(text(false), provider);
        assert_eq!(text(true), stored);
    }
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
    let receipt: Vec<_> = (0..40).map(|i| format!("service-{i:02}")).collect();
    let stored = |url, path, fragment, services: &[String], apps, pairs| {
        consent_destination(
            url,
            Stored {
                names: &receipt,
                services,
                path,
                fragment,
                apps,
                pairs,
            },
        )
    };
    let exact = |url| stored(url, true, false, &receipt, 1, 41);
    assert_eq!(exact(Some(good)), Use);
    assert_eq!(exact(None), NamesOnly);
    for url in [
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
    for (path, fragment, apps, pairs) in [
        (false, false, 1, 41),
        (true, true, 1, 41),
        (true, false, 2, 41),
        (true, false, 1, 42),
        (true, false, 1, 0),
    ] {
        assert_eq!(
            stored(Some(good), path, fragment, &receipt, apps, pairs),
            NamesOnly
        );
    }
    let check = |services: &[String]| stored(Some(good), true, false, services, 1, 41);
    let mut query = receipt.clone();
    assert_eq!(check(&query), Use);
    query.swap(38, 39);
    assert_eq!(check(&query), NamesOnly);
    query[39] = query[38].clone();
    assert_eq!(check(&query), NamesOnly);
    assert_eq!(check(&receipt[..39]), NamesOnly);
    let mut longer = receipt.clone();
    longer.push("extra".to_owned());
    assert_eq!(check(&longer), NamesOnly);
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
