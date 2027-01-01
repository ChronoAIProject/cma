use cma_conversation_types::sandbox::agent_io::{is_first_message, AgentSourceKind};
use cma_types::resource_access::ResourceActor;

verus! {

pub fn check_first_message(actor: &ResourceActor, source: AgentSourceKind) {
    let first = is_first_message(actor, source);
    let trigger = is_first_message(actor, AgentSourceKind::Trigger);
    let onboarding = is_first_message(actor, AgentSourceKind::Onboarding);
    let api = is_first_message(actor, AgentSourceKind::Api);
    let ghost start_source = source is Trigger || source is Onboarding;
    let ghost ordinary_actor = actor is Human || actor is Api || actor is Channel;
    let ghost exact = first == !(ordinary_actor && !start_source)
        && trigger && onboarding
        && (ordinary_actor ==> !api)
        && ((actor is Trigger) ==> api);
    assert(exact); // checks first_message_rule with check_first_message in boundary::vocabulary::first_message_uses_the_retained_actor_and_source
}

}
