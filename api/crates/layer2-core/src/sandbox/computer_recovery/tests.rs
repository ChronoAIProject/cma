use super::*;

fn facts() -> Facts<'static> {
    Facts {
        browser: Some(Availability::TemporarilyUnavailable),
        control_writable: false,
        desktop: false,
        live: true,
        owner: true,
        enable_policy: true,
        takeover_policy: false,
        manual: true,
        incarnation: Some("runtime"),
    }
}

fn actions(facts: Facts<'_>) -> Vec<Action> {
    facts
        .actions(true)
        .3
        .into_iter()
        .map(|action| action.kind)
        .collect()
}

#[test]
fn pending_observation_offers_recheck_and_original_conversation_only() {
    assert_eq!(actions(facts()), [Action::Recheck, Action::ManualReview]);
    assert_eq!(
        actions(Facts {
            browser: None,
            ..facts()
        }),
        [Action::Recheck, Action::ManualReview,]
    );
    assert_eq!(
        actions(Facts {
            manual: false,
            owner: false,
            ..facts()
        }),
        [Action::Recheck]
    );
}

#[test]
fn browser_view_enable_and_control_are_independent() {
    assert_eq!(
        actions(Facts {
            browser: Some(Availability::NotEnabled),
            ..facts()
        }),
        [Action::EnableBrowser, Action::ManualReview]
    );
    assert_eq!(
        actions(Facts {
            browser: Some(Availability::NotEnabled),
            enable_policy: false,
            ..facts()
        }),
        [Action::ManualReview]
    );
    assert_eq!(
        actions(Facts {
            browser: Some(Availability::Available),
            control_writable: true,
            ..facts()
        }),
        [Action::OpenScreen, Action::ManualReview]
    );
    assert_eq!(
        actions(Facts {
            browser: Some(Availability::Available),
            control_writable: true,
            takeover_policy: true,
            ..facts()
        }),
        [
            Action::OpenScreen,
            Action::TakeControl,
            Action::ManualReview
        ]
    );
    assert_eq!(
        actions(Facts {
            browser: Some(Availability::Available),
            takeover_policy: true,
            ..facts()
        }),
        [Action::OpenScreen, Action::ManualReview]
    );
}

#[test]
fn desktop_and_expired_runtime_do_not_inherit_browser_actions() {
    assert_eq!(
        actions(Facts {
            desktop: true,
            ..facts()
        }),
        [Action::OpenScreen, Action::ManualReview]
    );
    assert_eq!(
        actions(Facts {
            browser: Some(Availability::NotEnabled),
            incarnation: None,
            ..facts()
        }),
        [Action::ManualReview]
    );
}

#[test]
fn standard_advisory_has_no_screen_actions_even_with_browser_authority() {
    for browser in [
        None,
        Some(Availability::NotEnabled),
        Some(Availability::TemporarilyUnavailable),
        Some(Availability::Available),
        Some(Availability::Forbidden),
    ] {
        for policy in [false, true] {
            for owner in [false, true] {
                let (screen, control, enable, actions) = Facts {
                    browser,
                    control_writable: true,
                    owner,
                    enable_policy: policy,
                    takeover_policy: policy,
                    ..facts()
                }
                .actions(false);
                assert_eq!(screen, Screen::None);
                assert_eq!(control, State::Unavailable);
                assert_eq!(enable, State::Unavailable);
                let kinds: Vec<_> = actions.into_iter().map(|action| action.kind).collect();
                assert_eq!(
                    kinds,
                    if owner {
                        vec![Action::ManualReview]
                    } else {
                        vec![]
                    }
                );
            }
        }
    }
    let (_, _, _, actions) = Facts {
        manual: false,
        ..facts()
    }
    .actions(false);
    assert!(actions.is_empty());
}
