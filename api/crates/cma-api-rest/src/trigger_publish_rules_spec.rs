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

}
