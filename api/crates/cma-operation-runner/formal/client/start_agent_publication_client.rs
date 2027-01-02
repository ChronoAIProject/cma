use cma_operation_runner::fenced_timeout::start_agent_publication::*;
use vstd::prelude::*;

verus! {

pub fn check_registry_publication() {
    let live = registry_publication(Some((true, true)), Some(false));
    let closed = registry_publication(Some((true, false)), Some(true));
    let stopped = registry_publication(Some((false, true)), Some(true));
    let read = registry_publication(None, None);
    let remove = registry_publication(None, Some(true));
    let wrong = registry_publication(None, Some(false));
    assert(live is AlreadyPublished && closed is NotAttached && stopped is NotAttached);
    assert(read is ReadStaged && remove is RemoveStaged);
    assert(wrong is NotAttached); // checks registry_publication_result with start_agent_publication_client::check_registry_publication in start_agent_publication::publication_keeps_the_exact_existing_entry_first
}

pub fn check_registry_activation() {
    let closed = registry_activation(false, None, None);
    let read = registry_activation(true, None, None);
    let stopped = registry_activation(true, Some(false), Some(None));
    let take = registry_activation(true, Some(true), None);
    let without_channel = registry_activation(true, Some(true), Some(None));
    let send = registry_activation(true, Some(true), Some(Some(None)));
    let applied = registry_activation(true, Some(true), Some(Some(Some(true))));
    let refused = registry_activation(true, Some(true), Some(Some(Some(false))));
    assert(closed is Abort && read is ReadTask && stopped is Abort && take is TakeActivation);
    assert(without_channel is Install && send is SendActivation && applied is Install);
    assert(refused is Abort); // checks registry_activation_result with start_agent_publication_client::check_registry_activation in start_agent_publication::activation_waits_for_the_actual_send
}

pub fn check_registry_published_read() {
    proof {
        reveal_strlit("conversation");
        reveal_strlit("other");
    }
    let expected = ("conversation", 3);
    let owned = Some(("conversation", 3, true, true));
    let missing = registry_published_read(expected, None, None);
    let read = registry_published_read(expected, owned, None);
    let live = registry_published_read(expected, owned, Some(true));
    let unowned = registry_published_read(expected, Some(("conversation", 3, true, false)), None);
    let wrong_id = registry_published_read(expected, Some(("other", 3, true, true)), Some(true));
    let wrong_generation = registry_published_read(expected, Some(("conversation", 4, true, true)), Some(true));
    let staged = registry_published_read(expected, Some(("conversation", 3, false, true)), Some(true));
    let stale = registry_published_read(expected, owned, Some(false));
    assert(missing is Refuse && read is ReadOwner && live is Accept && unowned is Accept);
    assert(wrong_id is Refuse && wrong_generation is Refuse && staged is Refuse);
    assert(stale is Refuse); // checks registry_published_read_result with start_agent_publication_client::check_registry_published_read in start_agent_publication::published_entry_requires_exact_conversation_and_live_ownership
}

pub fn check_registry_verified_placement() {
    proof {
        reveal_strlit("agent");
        reveal_strlit("sandbox");
        reveal_strlit("other");
        reveal_strlit("conversation");
    }
    let expected = ("agent", "sandbox");
    let wanted = ("conversation", 3, 7);
    let lost = Some((Some("conversation"), 3, 7, true));
    let missing = registry_verified_placement(expected, None, wanted, lost);
    let wrong_agent = registry_verified_placement(expected, Some(("other", "sandbox")), wanted, lost);
    let wrong_sandbox = registry_verified_placement(expected, Some(("agent", "other")), wanted, lost);
    let recovered = registry_verified_placement(expected, Some(expected), wanted, lost);
    let absent = registry_verified_placement(expected, Some(expected), wanted, None);
    let unfenced = registry_verified_placement(expected, Some(expected), wanted, Some((Some("conversation"), 3, 7, false)));
    let wrong_fence = registry_verified_placement(expected, Some(expected), wanted, Some((Some("conversation"), 3, 6, true)));
    assert(missing is Refuse && wrong_agent is Refuse && wrong_sandbox is Refuse);
    assert(recovered is Recover && absent is CheckWatermark && unfenced is CheckWatermark);
    assert(wrong_fence is CheckWatermark); // checks registry_verified_placement_result with start_agent_publication_client::check_registry_verified_placement in start_agent_publication::verified_placement_requires_exact_recovery_and_authority
}

}
