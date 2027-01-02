verus! {

pub open spec fn lane_activation_selection_rule(
    selected: Option<bool>,
    operator_replicas: Option<u32>,
    target_replicas: u32,
    result: LaneActivationSelection,
) -> bool {
    let selected_target = selected == Some(true);
    let disabled_custom = selected == Some(false)
        && operator_replicas == Some(0) && target_replicas == 0;
    &&& (result is Selected) <==> selected_target
    &&& (result is DisabledOutsideSelection) <==> disabled_custom
    &&& (result is Refused) <==> !(selected_target || disabled_custom)
}

pub open spec fn lane_activation_write_rule(matched: u64, result: bool) -> bool {
    result <==> matched > 0
}

}
