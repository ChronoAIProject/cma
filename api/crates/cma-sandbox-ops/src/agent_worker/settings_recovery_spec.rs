verus! {

pub open spec fn equal_setting_field(observed: Option<&str>, current: Option<&str>) -> bool {
    match observed {
        None => current.is_none(),
        Some(value) => current.is_some() && current.unwrap()@ == value@,
    }
}

pub open spec fn pending_settings_operation(operation: Option<SettingsReplay>) -> bool {
    operation.is_some()
        && (operation.unwrap().delivery is DispatchFenced || operation.unwrap().delivery is RecoveryRequired)
}

pub open spec fn same_settings_replay_rule(
    observed: Option<SettingsReplay>,
    current: Option<SettingsReplay>,
    result: bool,
) -> bool {
    result <==> (
        (!pending_settings_operation(observed) && !pending_settings_operation(current))
        || match (observed, current) {
            (Some(a), Some(b)) => a.delivery == b.delivery
                && a.sequence == b.sequence
                && a.runtime_generation == b.runtime_generation
                && a.turn_sequence == b.turn_sequence
                && forall|i: int| 0 <= i < a.evidence@.len()
                    ==> equal_setting_field(#[trigger] a.evidence@[i], b.evidence@[i]),
            _ => false,
        }
    )
}

}
