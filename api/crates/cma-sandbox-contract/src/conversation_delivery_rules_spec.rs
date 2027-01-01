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

}
