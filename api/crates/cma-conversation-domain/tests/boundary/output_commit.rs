use cma_conversation_domain::delivery_evidence::DeliveryStage;
use cma_conversation_domain::output_commit::{
    prompt_is_finished, proves_prompt_origin, publishes_head, restart_effect,
    retires_queued_message, RestartEffect, RestartUpdate,
};

#[test]
fn a_restart_replays_no_history() {
    let effect = restart_effect;
    assert_eq!(effect(RestartUpdate::Bookkeeping), RestartEffect::Keep);
    assert_eq!(effect(RestartUpdate::History), RestartEffect::ReceiptOnly);
    assert_eq!(
        effect(RestartUpdate::UnpromptedOutput),
        RestartEffect::ReceiptOnly
    );
    assert_eq!(effect(RestartUpdate::LiveOutput), RestartEffect::Refuse);
}

#[test]
fn an_empty_commit_is_silent() {
    assert!(!publishes_head(0, false));
    assert!(publishes_head(0, true));
    assert!(publishes_head(1, false));
    assert!(publishes_head(usize::MAX, true));
}

#[test]
fn only_an_observed_prompt_is_finished() {
    for stage in [
        DeliveryStage::Fenced,
        DeliveryStage::Written,
        DeliveryStage::Observed,
        DeliveryStage::NotWritten,
        DeliveryStage::Uncertain,
        DeliveryStage::RuntimeLost,
    ] {
        let observed = stage == DeliveryStage::Observed;
        assert_eq!(prompt_is_finished(4, 4, stage, true, true), observed);
        assert!(!prompt_is_finished(4, 5, stage, true, true));
        assert!(!prompt_is_finished(4, 4, stage, false, true));
        assert!(!prompt_is_finished(4, 4, stage, true, false));
    }
}

#[test]
fn the_start_row_names_its_prompt() {
    assert!(proves_prompt_origin(true, 4, 4, 4, true));
    assert!(!proves_prompt_origin(false, 4, 4, 4, true));
    assert!(!proves_prompt_origin(true, 5, 4, 4, true));
    assert!(!proves_prompt_origin(true, 4, 5, 4, true));
    assert!(!proves_prompt_origin(true, 4, 4, 5, true));
    assert!(!proves_prompt_origin(true, 4, 4, 4, false));
}

#[test]
fn only_the_named_message_leaves_the_queue() {
    for bits in 0..8u8 {
        let [delivered, payload, dispatch] = [1, 2, 4].map(|bit| bits & bit != 0);
        assert_eq!(
            retires_queued_message(4, 4, delivered, payload, dispatch),
            bits == 7
        );
        assert!(!retires_queued_message(5, 4, delivered, payload, dispatch));
    }
}
