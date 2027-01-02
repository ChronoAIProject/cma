verus! {

#[verifier::prophetic]
pub open spec fn worker_read_once<D, F: FnOnce() -> D>(callback: F) -> bool {
    &&& callback.requires(())
    &&& exists|value: D| #[trigger] callback.ensures((), value)
    &&& forall|first: D, second: D|
        #[trigger] callback.ensures((), first) && #[trigger] callback.ensures((), second)
            ==> first == second
}

#[verifier::prophetic]
pub open spec fn prompt_answers<'a, O, D, F: FnOnce(&'a O) -> bool, G: FnOnce() -> D>(
    owner: Option<&'a O>, message: bool, can_start: F, cooldown: G,
) -> bool {
    if message && owner is Some {
        let actual = owner.unwrap();
        &&& can_start.requires((actual,))
        &&& exists|ready: bool| #[trigger] can_start.ensures((actual,), ready)
        &&& forall|first: bool, second: bool|
            #[trigger] can_start.ensures((actual,), first) && #[trigger] can_start.ensures((actual,), second)
                ==> first == second
        &&& forall|ready: bool| #[trigger] can_start.ensures((actual,), ready) && !ready
            ==> worker_read_once(cooldown)
    } else {
        owner is None || !message
    }
}

#[verifier::prophetic]
pub open spec fn turn_prompt_cooldown_rule<'a, O, D, F: FnOnce(&'a O) -> bool, G: FnOnce() -> D>(
    owner: Option<&'a O>, message: bool, can_start: F, cooldown: G, result: Option<D>,
) -> bool {
    if message && owner is Some {
        let actual = owner.unwrap();
        exists|ready: bool| #[trigger] can_start.ensures((actual,), ready)
            && if ready { result == None } else {
                result matches Some(delay) && cooldown.ensures((), delay)
            }
    } else {
        result is None
    }
}

pub open spec fn fast_preparation(channel_actor: bool, channel_source: bool, priority: u8) -> bool {
    channel_actor && channel_source || priority == 0
}

#[verifier::prophetic]
pub open spec fn prepare_delay_answers<D, F: FnOnce() -> D>(
    channel_actor: bool, channel_source: bool, priority: u8, fallback: F,
) -> bool {
    !fast_preparation(channel_actor, channel_source, priority) ==> worker_read_once(fallback)
}

#[verifier::prophetic]
pub open spec fn turn_prepare_delay_rule<D, F: FnOnce() -> D>(
    channel_actor: bool, channel_source: bool, priority: u8, fast: D, fallback: F, result: D,
) -> bool {
    if fast_preparation(channel_actor, channel_source, priority) {
        result == fast
    } else {
        fallback.ensures((), result)
    }
}

}
