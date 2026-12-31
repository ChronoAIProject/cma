verus! {

pub open spec fn public_preview_cache_rule(status: u16, result: bool) -> bool {
    result <==> status == 200 || status == 404
}

pub open spec fn trigger_write_authority_rule(
    command: TriggerWrite, result: TriggerWriteAuthority,
) -> bool {
    let publisher = command is Create || command is Delete;
    let same_owner_target = if let TriggerWriteAuthority::ExistingOwner(id) = result {
        command == TriggerWrite::Update(id)
            || command == TriggerWrite::Publish(id)
            || command == TriggerWrite::Retire(id)
            || command == TriggerWrite::CreatePlacement(id)
            || command == TriggerWrite::RetirePlacement(id)
    } else {
        false
    };
    (publisher && result is Publisher) || (!publisher && same_owner_target)
}

pub open spec fn trigger_command_stage_rule<G, T, R>(
    claim: Result<(G, Result<T, R>), R>,
    result: TriggerCommandStage<G, T, R>,
) -> bool {
    match result {
        TriggerCommandStage::ReturnResponse(response) => claim == Err(response),
        TriggerCommandStage::RetainBodyRefusal(guard, body) => claim == Ok((guard, Err(body))),
        TriggerCommandStage::Execute(guard, body) => claim == Ok((guard, Ok(body))),
    }
}

pub open spec fn trigger_publisher_capability_rule(result: Capability) -> bool {
    result == Capability::PublishTriggers
}

pub open spec fn trigger_placement_filter_rule<E>(
    query: Result<bool, E>, result: Option<bool>,
) -> bool {
    &&& (result.is_some() <==> query.is_ok())
    &&& (result.is_some() ==> query == Ok(result.unwrap()))
}

}
