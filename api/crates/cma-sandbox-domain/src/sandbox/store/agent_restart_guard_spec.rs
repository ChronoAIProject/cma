use crate::lease::lease_facts;
use cma_types::clock::utc_text_result;

verus! {

pub open spec fn restart_ready_guard_rule(
    state: RestartState<'_>, lease: &ActiveOpLease, receipt: RestartReceipt<'_>,
    effect_key: &str, at: &str, ready: bool,
) -> bool {
    let custody = lease_facts(lease);
    let same_lease = match state.held_lease {
        Some(held) => lease_facts(held) == custody,
        None => false,
    };
    let same_conversation = match state.conversation_id {
        Some(conversation) => conversation@ == receipt.conversation_id@,
        None => false,
    };
    let admitted =
        state.status is Restarting && same_lease
        && state.fence == custody.2 && custody.2 > 0
        && custody.1 is RestartAgent && custody.7 is Executing
        && receipt.fence == custody.2 && receipt.effect_key@ == effect_key@
        && receipt.agent_id@ == state.agent_id@ && same_conversation
        && state.runtime_generation is Some && state.runtime_generation->0 > 0
        && state.active_turn is None && !state.stop_requested
        && exists |appended: u64, updated: u64|
            #[trigger] utc_text_result(at, Some(appended))
                && #[trigger] utc_text_result(state.updated_at, Some(updated))
                && appended >= updated;
    ready == admitted
}

}
