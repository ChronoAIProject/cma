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
pub open spec fn prompt_answers<'a, C, M, O, D, F: FnOnce(&'a O) -> bool, G: FnOnce() -> D>(
    owner: Option<&'a O>, command: &AgentCommand<C, M>, can_start: F, cooldown: G,
) -> bool {
    if command is Message && owner is Some {
        let actual = owner.unwrap();
        &&& can_start.requires((actual,))
        &&& exists|ready: bool| #[trigger] can_start.ensures((actual,), ready)
        &&& forall|first: bool, second: bool|
            #[trigger] can_start.ensures((actual,), first) && #[trigger] can_start.ensures((actual,), second)
                ==> first == second
        &&& forall|ready: bool| #[trigger] can_start.ensures((actual,), ready) && !ready
            ==> worker_read_once(cooldown)
    } else {
        owner is None || !(command is Message)
    }
}

#[verifier::prophetic]
pub open spec fn turn_prompt_cooldown_rule<'a, C, M, O, D, F: FnOnce(&'a O) -> bool, G: FnOnce() -> D>(
    owner: Option<&'a O>, command: &AgentCommand<C, M>, can_start: F, cooldown: G, result: Option<D>,
) -> bool {
    if command is Message && owner is Some {
        let actual = owner.unwrap();
        exists|ready: bool| #[trigger] can_start.ensures((actual,), ready)
            && if ready { result == None } else {
                result matches Some(delay) && cooldown.ensures((), delay)
            }
    } else {
        result is None
    }
}

pub open spec fn interrupt_priority<C, M>(command: &AgentCommand<C, M>) -> bool {
    *command matches AgentCommand::Message { order: AgentInputOrder::InterruptAfterTurn { .. }, .. }
}

pub open spec fn turn_queue_priority_rule<C, M>(
    command: &AgentCommand<C, M>, admission: u64, result: (u8, u64),
) -> bool {
    &&& result.1 == admission
    &&& (interrupt_priority(command) ==> result.0 == 0)
    &&& (!interrupt_priority(command) ==> result.0 == 1)
}

pub open spec fn fast_preparation<C, M>(
    command: &AgentCommand<C, M>, actor: &AgentActor, source: AgentSourceKind,
) -> bool {
    (actor is Channel && source is Channel) || interrupt_priority(command)
}

#[verifier::prophetic]
pub open spec fn prepare_delay_answers<C, M, D, F: FnOnce() -> D>(
    command: &AgentCommand<C, M>, actor: &AgentActor, source: AgentSourceKind, fallback: F,
) -> bool {
    !fast_preparation(command, actor, source) ==> worker_read_once(fallback)
}

#[verifier::prophetic]
pub open spec fn turn_prepare_delay_rule<C, M, D, F: FnOnce() -> D>(
    command: &AgentCommand<C, M>, actor: &AgentActor, source: AgentSourceKind, fast: D, fallback: F, result: D,
) -> bool {
    if fast_preparation(command, actor, source) {
        result == fast
    } else {
        fallback.ensures((), result)
    }
}

}
