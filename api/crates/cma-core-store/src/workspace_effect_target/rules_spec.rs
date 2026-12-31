verus! {

pub open spec fn workspace_effect_parent_rule(claimed_id: &str, parent_id: &str, claimed_owner: &str, parent_owner: &str, allowed: bool) -> bool {
    allowed <==> (claimed_id@, claimed_owner@) == (parent_id@, parent_owner@)
}

pub open spec fn workspace_effect_kind_rule(status: &str, operation: EffectOperation, kind: Option<(&'static str, &'static str)>) -> bool {
    let creates = status@ == "preparing"@ && operation is Create;
    let removes = status@ == "removing"@ && operation is Remove;
    &&& (kind is Some <==> creates || removes)
    &&& (kind matches Some((record_status, name)) ==> (
        record_status@ == status@
        && (creates ==> name@ == "create_workspace"@)
        && (removes ==> name@ == "remove_workspace"@)
    ))
}

pub open spec fn workspace_effect_generation_rule(observed: Option<u64>, retained: u64, generation: Option<u64>) -> bool {
    &&& (generation is Some <==> retained > 0 && observed == Some(retained))
    &&& (generation matches Some(value) ==> value == retained)
}

pub open spec fn workspace_effect_window_rule(executing: bool, window: EffectPinWindow) -> bool {
    (window is BeforeDeadlineOrAlreadyPinned) <==> executing
}

}
