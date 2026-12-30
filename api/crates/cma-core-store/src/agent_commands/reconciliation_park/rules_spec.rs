verus! {
    pub open spec fn unchecked_reconciliation_park_rule(
        reason: &str,
        parked: Option<bool>,
        checked: Option<bool>,
        recheck: Option<&str>,
        eligible: bool,
    ) -> bool {
        eligible <==> parked == Some(true) && (checked != Some(true)
            || match recheck { Some(stored) => stored@ != reason@, None => true })
    }

    pub open spec fn has_target_loss_code(current: Option<&str>, original: Option<&str>, label: &str) -> bool {
        (match current { Some(code) => code@ == label@, None => false })
            || (match original { Some(code) => code@ == label@, None => false })
    }

    pub open spec fn reconciliation_target_loss_priority_rule(
        current: Option<&str>,
        original: Option<&str>,
        reason: Option<Reason>,
    ) -> bool {
        let replaced = has_target_loss_code(current, original, "stop_response_runtime_replaced");
        let changed = has_target_loss_code(current, original, "stop_response_turn_changed");
        let settled = has_target_loss_code(current, original, "stop_response_source_settled");
        (reason == Some(Reason::StopResponseRuntimeReplaced) <==> replaced)
            && (reason == Some(Reason::StopResponseTurnChanged) <==> !replaced && changed)
            && (reason == Some(Reason::StopResponseSourceSettled) <==> !replaced && !changed && settled)
            && (reason == None <==> !replaced && !changed && !settled)
    }
}
