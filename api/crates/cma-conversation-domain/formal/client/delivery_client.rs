use cma_conversation_domain::delivery_evidence::{
    delivery_effect, delivery_may_become, dispatch_runtime_is_lost, evident_turn, expired_interrupt_ended,
    interrupt_missed_turn, outcome_step, proves_missed_interrupt, releases_command_lease, source_was_deferred,
    valid_evident_fence, DeliveryEffect, DeliveryStage, EndedInterrupt, EvidentOutcome, OutcomeStep,
};
use cma_conversation_domain::stale_settlement::{
    accepts_turn_seal, delivery_is_settleable, seal_proves_prompt, seal_proves_unwritten, stale_turn_is_settleable,
    StaleTurn,
};

verus! {

pub fn check_evident_turn() {
    let own = evident_turn(4, 4, 4, true, true);
    let control = evident_turn(4, 4, 4, false, false);
    let other = evident_turn(5, 5, 4, true, false);
    let moved = evident_turn(5, 4, 4, true, true);
    let foreign = evident_turn(4, 4, 4, true, false);
    assert(own == Some(true) && control == Some(true) && other == Some(false) && moved is None && foreign is None); // checks evident_turn_rule with check_evident_turn in delivery_evidence::a_turn_row_names_its_position_and_command
}

pub fn check_evident_fence() {
    let message = valid_evident_fence(true, true, true, None, 4);
    let control = valid_evident_fence(true, true, false, Some(4), 4);
    let early = valid_evident_fence(true, true, false, None, 4);
    let other = valid_evident_fence(true, true, false, Some(5), 4);
    let moved = valid_evident_fence(false, true, true, Some(4), 4);
    let foreign = valid_evident_fence(true, false, true, Some(4), 4);
    assert(message && control && !early && !other && !moved && !foreign); // checks evident_fence_rule with check_evident_fence in delivery_evidence::a_control_is_fenced_inside_its_turn
}

pub fn check_delivery_step() {
    let written = delivery_may_become(DeliveryStage::Fenced, DeliveryStage::Written);
    let recovered = delivery_may_become(DeliveryStage::Uncertain, DeliveryStage::NotWritten);
    let observed = delivery_may_become(DeliveryStage::Written, DeliveryStage::Observed);
    let repeated = delivery_may_become(DeliveryStage::RuntimeLost, DeliveryStage::RuntimeLost);
    let back = delivery_may_become(DeliveryStage::Uncertain, DeliveryStage::Fenced);
    let doubted = delivery_may_become(DeliveryStage::Written, DeliveryStage::Uncertain);
    let revived = delivery_may_become(DeliveryStage::NotWritten, DeliveryStage::Written);
    assert(written && recovered && observed && repeated && !back && !doubted && !revived); // checks delivery_step_rule with check_delivery_step in delivery_evidence::a_settled_delivery_does_not_change
}

pub fn check_delivery_effect() {
    let control = delivery_effect(DeliveryStage::Written, false, false, false);
    let lost = delivery_effect(DeliveryStage::RuntimeLost, true, true, false);
    let waits = delivery_effect(DeliveryStage::Uncertain, true, true, false);
    let resumes = delivery_effect(DeliveryStage::Observed, true, true, false);
    let approval = delivery_effect(DeliveryStage::Observed, true, true, true);
    let ordinary = delivery_effect(DeliveryStage::Uncertain, true, false, false);
    assert(control is Completes && lost is Fails && waits is WaitsForAction && resumes is Resumes && approval is Nothing && ordinary is Nothing); // checks delivery_effect_rule with check_delivery_effect in delivery_evidence::each_stage_has_one_effect
}

pub fn check_outcome_step() {
    let first = outcome_step(EvidentOutcome::Open, false, EvidentOutcome::Failed, false);
    let repeated = outcome_step(EvidentOutcome::Completed, false, EvidentOutcome::Completed, false);
    let kept = outcome_step(EvidentOutcome::Failed, true, EvidentOutcome::Cancelled, false);
    let replaced = outcome_step(EvidentOutcome::Cancelled, false, EvidentOutcome::Failed, true);
    let late = outcome_step(EvidentOutcome::Failed, false, EvidentOutcome::Cancelled, false);
    let other = outcome_step(EvidentOutcome::Completed, false, EvidentOutcome::Failed, true);
    assert(first is Take && repeated is Take && kept is Keep && replaced is Take && late is Refuse && other is Refuse); // checks outcome_step_rule with check_outcome_step in delivery_evidence::a_lost_runtime_outweighs_a_cancellation
}

pub fn check_missed_turn() {
    let written = interrupt_missed_turn(true, 4, 4, Some(4), DeliveryStage::Written);
    let uncertain = interrupt_missed_turn(true, 4, 4, Some(4), DeliveryStage::Uncertain);
    let message = interrupt_missed_turn(false, 4, 4, Some(4), DeliveryStage::Written);
    let other = interrupt_missed_turn(true, 5, 4, Some(5), DeliveryStage::Written);
    let idle = interrupt_missed_turn(true, 4, 4, None, DeliveryStage::Written);
    let observed = interrupt_missed_turn(true, 4, 4, Some(4), DeliveryStage::Observed);
    assert(written && uncertain && !message && !other && !idle && !observed); // checks missed_turn_rule with check_missed_turn in delivery_evidence::an_interrupt_misses_only_its_own_turn
}

pub fn check_deferred_source() {
    let deferred = source_was_deferred(true, DeliveryStage::NotWritten, Some((4, true)), 5, true);
    let failure = source_was_deferred(false, DeliveryStage::NotWritten, Some((4, true)), 5, true);
    let written = source_was_deferred(true, DeliveryStage::Written, Some((4, true)), 5, true);
    let later = source_was_deferred(true, DeliveryStage::NotWritten, Some((4, true)), 6, true);
    let moved = source_was_deferred(true, DeliveryStage::NotWritten, Some((4, false)), 5, true);
    let unmarked = source_was_deferred(true, DeliveryStage::NotWritten, None, 5, true);
    let other = source_was_deferred(true, DeliveryStage::NotWritten, Some((4, true)), 5, false);
    assert(deferred && !failure && !written && !later && !moved && !unmarked && !other); // checks deferred_source_rule with check_deferred_source in delivery_evidence::a_deferral_follows_the_missing_write
}

pub fn check_proved_miss() {
    let proved = proves_missed_interrupt(true, DeliveryStage::Written, Some(5), 4, true);
    let idle = proves_missed_interrupt(true, DeliveryStage::Written, None, 4, true);
    let failed = proves_missed_interrupt(false, DeliveryStage::Written, None, 4, true);
    let uncertain = proves_missed_interrupt(true, DeliveryStage::Uncertain, None, 4, true);
    let active = proves_missed_interrupt(true, DeliveryStage::Written, Some(4), 4, true);
    let open = proves_missed_interrupt(true, DeliveryStage::Written, None, 4, false);
    assert(proved && idle && !failed && !uncertain && !active && !open); // checks proved_miss_rule with check_proved_miss in delivery_evidence::a_written_interrupt_after_its_turn_has_missed
}

pub fn check_expired_interrupt() {
    let state = EndedInterrupt {
        same_operation: true, command_open: true, same_delivery: true, own_lease: true, agent_idle: true, outcome_open: true,
    };
    let ended = expired_interrupt_ended(state, 9, 9);
    let early = expired_interrupt_ended(state, 8, 9);
    let operation = expired_interrupt_ended(EndedInterrupt { same_operation: false, ..state }, 9, 9);
    let command = expired_interrupt_ended(EndedInterrupt { command_open: false, ..state }, 9, 9);
    let delivery = expired_interrupt_ended(EndedInterrupt { same_delivery: false, ..state }, 9, 9);
    let lease = expired_interrupt_ended(EndedInterrupt { own_lease: false, ..state }, 9, 9);
    let agent = expired_interrupt_ended(EndedInterrupt { agent_idle: false, ..state }, 9, 9);
    let outcome = expired_interrupt_ended(EndedInterrupt { outcome_open: false, ..state }, 9, 9);
    assert(ended && !early && !operation && !command && !delivery && !lease && !agent && !outcome); // checks expired_interrupt_rule with check_expired_interrupt in delivery_evidence::an_expired_interrupt_needs_every_record
}

pub fn check_dispatch_runtime() {
    let current = dispatch_runtime_is_lost(true, Some(4), 4);
    let ended = dispatch_runtime_is_lost(false, Some(4), 4);
    let newer = dispatch_runtime_is_lost(true, Some(5), 4);
    let none = dispatch_runtime_is_lost(true, None, 4);
    assert(!current && ended && newer && none); // checks dispatch_runtime_rule with check_dispatch_runtime in delivery_evidence::a_new_generation_loses_the_dispatch
}

pub fn check_released_lease() {
    let ended = releases_command_lease(true, DeliveryStage::Fenced);
    let written = releases_command_lease(false, DeliveryStage::Written);
    let observed = releases_command_lease(false, DeliveryStage::Observed);
    let uncertain = releases_command_lease(false, DeliveryStage::Uncertain);
    assert(ended && written && observed && !uncertain); // checks released_lease_rule with check_released_lease in delivery_evidence::an_uncertain_write_keeps_its_lease
}

pub fn check_settleable_delivery() {
    let written = delivery_is_settleable(DeliveryStage::Written, None);
    let fenced = delivery_is_settleable(DeliveryStage::Fenced, Some(DeliveryStage::Fenced));
    let absent = delivery_is_settleable(DeliveryStage::Fenced, None);
    let uncertain = delivery_is_settleable(DeliveryStage::Fenced, Some(DeliveryStage::Uncertain));
    let lost = delivery_is_settleable(DeliveryStage::RuntimeLost, Some(DeliveryStage::Written));
    assert(written && fenced && !absent && !uncertain && !lost); // checks settleable_delivery_rule with check_settleable_delivery in stale_settlement::only_an_identifiable_message_is_probed
}

pub fn check_stale_turn() {
    let turn = StaleTurn {
        agent_working: true, owned: true, parent_active: true, open_message: true, same_dispatch: true, probe: true,
        blocked: false, checkpoint: true,
    };
    let settleable = stale_turn_is_settleable(turn);
    let agent = stale_turn_is_settleable(StaleTurn { agent_working: false, ..turn });
    let owner = stale_turn_is_settleable(StaleTurn { owned: false, ..turn });
    let parent = stale_turn_is_settleable(StaleTurn { parent_active: false, ..turn });
    let message = stale_turn_is_settleable(StaleTurn { open_message: false, ..turn });
    let dispatch = stale_turn_is_settleable(StaleTurn { same_dispatch: false, ..turn });
    let probe = stale_turn_is_settleable(StaleTurn { probe: false, ..turn });
    let blocked = stale_turn_is_settleable(StaleTurn { blocked: true, ..turn });
    let checkpoint = stale_turn_is_settleable(StaleTurn { checkpoint: false, ..turn });
    assert(settleable && !agent && !owner && !parent && !message && !dispatch && !probe && !blocked && !checkpoint); // checks stale_turn_rule with check_stale_turn in stale_settlement::every_record_names_the_stale_turn
}

pub fn check_unwritten_seal() {
    let unwritten = seal_proves_unwritten(true, false, true, true);
    let other = seal_proves_unwritten(false, false, true, true);
    let stopped = seal_proves_unwritten(true, true, true, true);
    let text = seal_proves_unwritten(true, false, false, true);
    let settled = seal_proves_unwritten(true, false, true, false);
    assert(unwritten && !other && !stopped && !text && !settled); // checks unwritten_seal_rule with check_unwritten_seal in stale_settlement::a_refusal_without_text_proves_the_missing_write
}

pub fn check_accepted_seal() {
    let turn = accepts_turn_seal(false, true, true, false, true, true);
    let unwritten = accepts_turn_seal(true, false, true, true, false, true);
    let foreign = accepts_turn_seal(false, false, true, true, true, true);
    let output = accepts_turn_seal(false, true, false, true, true, true);
    let uncovered = accepts_turn_seal(false, true, true, false, false, true);
    let undated = accepts_turn_seal(false, true, true, true, true, false);
    assert(turn && unwritten && !foreign && !output && !uncovered && !undated); // checks accepted_seal_rule with check_accepted_seal in stale_settlement::a_seal_covers_the_unfinished_text
}

pub fn check_sealed_prompt() {
    let proves = seal_proves_prompt(false, Some((4, true)), 4);
    let refused = seal_proves_prompt(true, Some((4, true)), 4);
    let later = seal_proves_prompt(false, Some((5, true)), 4);
    let settled = seal_proves_prompt(false, Some((4, false)), 4);
    let none = seal_proves_prompt(false, None, 4);
    assert(proves && !refused && !later && !settled && !none); // checks sealed_prompt_rule with check_sealed_prompt in stale_settlement::a_stop_proves_only_its_own_prompt
}

}
