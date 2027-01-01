use super::rules::{self, ChoiceReply, EffortOutcome, ReplyPhase, RetainedPlan};

#[test]
fn one_retry_is_spent_across_model_effort_and_reload() {
    let (resend, budget) = rules::retry_plan(None, true);
    assert!(!resend);
    assert!(budget);
    assert_eq!(rules::retry_plan(Some(false), budget), (false, true));
    let (resend, budget) = rules::retry_plan(Some(true), budget);
    assert!(resend);
    assert!(!budget);
    assert_eq!(rules::retry_plan(Some(true), budget), (false, false));
    assert_eq!(rules::retry_plan(Some(false), budget), (false, false));
}

#[test]
fn retained_configuration_keeps_the_actual_plan_and_only_a_reload_replaces_it() {
    let original = 3;
    assert!(matches!(
        rules::restore_plan::<u8>(None, true, true),
        RetainedPlan::Skip { channel_low: true }
    ));
    assert!(matches!(
        rules::restore_plan(Some((&original, None, true, Some("ignored"))), true, false),
        RetainedPlan::Skip { channel_low: false }
    ));
    for (loaded, reopened, expected) in [
        (false, false, false),
        (true, false, true),
        (false, true, true),
    ] {
        let plan = rules::restore_plan(
            Some((&original, Some("model"), reopened, Some("prompt"))),
            loaded,
            true,
        );
        let RetainedPlan::Restore {
            settings,
            choices,
            instructions,
        } = plan
        else {
            panic!("model selection must retain the settings");
        };
        assert!(std::ptr::eq(settings, &original));
        assert_eq!(choices, expected);
        assert_eq!(instructions, Some("prompt"));
    }
    assert_eq!(rules::after_reload(3, None), 3);
    assert_eq!(rules::after_reload(3, Some(5)), 5);
}

#[test]
fn only_acknowledged_loaded_choices_are_applied() {
    assert_eq!(rules::model_request(None), Err(()));
    assert_eq!(rules::model_request(Some("")), Ok(""));
    for (error, object) in [(Some(false), true), (None, false)] {
        assert!(matches!(
            rules::reply_action(
                ReplyPhase::Model {
                    result_is_object: object
                },
                error
            ),
            ChoiceReply::Malformed
        ));
    }
    assert!(matches!(
        rules::reply_action(
            ReplyPhase::Model {
                result_is_object: true
            },
            Some(true)
        ),
        ChoiceReply::Refused
    ));
    assert!(matches!(
        rules::reply_action(
            ReplyPhase::Model {
                result_is_object: true
            },
            None
        ),
        ChoiceReply::CheckAcknowledgement
    ));
    assert!(matches!(
        rules::reply_action(ReplyPhase::Effort, Some(true)),
        ChoiceReply::Refused
    ));
    assert!(matches!(
        rules::reply_action(ReplyPhase::Effort, Some(false)),
        ChoiceReply::Malformed
    ));
    assert!(matches!(
        rules::effort_outcome(false),
        EffortOutcome::Unavailable
    ));
    assert!(matches!(
        rules::effort_outcome(true),
        EffortOutcome::Applied
    ));
}

#[tokio::test]
async fn lost_rpc_leaves_retry_credit_and_propagates_the_error() {
    use std::cell::Cell;

    let bridge = crate::hosted::live::acp::ingress::fixture::fixture().bridge;
    let mut retry_available = true;
    let calls = Cell::new(0);
    let result = bridge
        .retry_choice_error(&mut retry_available, || {
            calls.set(calls.get() + 1);
            std::future::ready(Err(crate::AdapterError::Unavailable(
                "fixture RPC lost".into(),
            )))
        })
        .await;

    assert!(matches!(
        result,
        Err(crate::AdapterError::Unavailable(message)) if message == "fixture RPC lost"
    ));
    assert_eq!(calls.get(), 1);
    assert!(retry_available);
}
