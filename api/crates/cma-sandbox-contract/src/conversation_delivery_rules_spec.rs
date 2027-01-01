verus! {

pub open spec fn conversation_delivery_rule(
    configuring: bool, refreshing: bool, prompt: bool, result: HandlerResult, route: DeliveryRoute,
) -> bool {
    if result is Written {
        route == DeliveryRoute::Written
    } else if (result is Unsupported && configuring) || (result is IdentityConflict && refreshing) {
        route == DeliveryRoute::RefuseAndContinue
    } else if result is PromptNotWritten && prompt {
        route == DeliveryRoute::RefuseAndClose
    } else {
        route == DeliveryRoute::AmbiguousAndClose
    }
}

pub open spec fn conversation_watch_rule(
    actual: bool, same_owner: Option<bool>, result: bool,
) -> bool {
    result <==> ((!actual && same_owner == None) || (actual && same_owner == Some(true)))
}


pub open spec fn watch_shapes_match(
    progress: bool, history: bool, retained_progress: bool, retained_history: bool,
) -> bool {
    progress == retained_progress && history == retained_history
}

#[verifier::prophetic]
pub open spec fn watch_owner_unique<F: FnOnce() -> bool>(owner: F) -> bool {
    !(owner.ensures((), true) && owner.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn watch_observation_rule<P: FnOnce() -> bool, H: FnOnce() -> bool>(
    progress: bool,
    history: bool,
    retained_progress: bool,
    retained_history: bool,
    progress_owned: P,
    history_owned: H,
    result: bool,
) -> bool {
    if watch_shapes_match(progress, history, retained_progress, retained_history) {
        (progress_owned.ensures((), false) && !result)
            || (progress_owned.ensures((), true) && history_owned.ensures((), result))
    } else {
        !result
    }
}

}
