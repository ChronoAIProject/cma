verus! {

pub open spec fn stored_target_mode_rule(label: &str, result: Option<WarmPoolMode>) -> bool {
    &&& (result == Some(WarmPoolMode::LaneDefault)) <==> label@ == "lane_default"@
    &&& (result == Some(WarmPoolMode::OperatorCustom)) <==> label@ == "operator_custom"@
    &&& (result == Some(WarmPoolMode::OnDemandCold)) <==> label@ == "on_demand_cold"@
    &&& (result is None) <==> (label@ != "lane_default"@ && label@ != "operator_custom"@
        && label@ != "on_demand_cold"@)
}

pub open spec fn stored_target_status_rule(label: &str, result: Option<WarmPoolStatus>) -> bool {
    &&& (result == Some(WarmPoolStatus::Preparing)) <==> label@ == "preparing"@
    &&& (result == Some(WarmPoolStatus::Active)) <==> label@ == "active"@
    &&& (result == Some(WarmPoolStatus::Draining)) <==> label@ == "draining"@
    &&& (result == Some(WarmPoolStatus::Removing)) <==> label@ == "removing"@
    &&& (result == Some(WarmPoolStatus::Retired)) <==> label@ == "retired"@
    &&& (result is None) <==> (label@ != "preparing"@ && label@ != "active"@
        && label@ != "draining"@ && label@ != "removing"@ && label@ != "retired"@)
}

pub open spec fn stored_target_revision_rule(stored: Option<u64>, result: u64) -> bool {
    &&& (stored is None ==> result == 1)
    &&& (stored matches Some(saved) ==> result == saved)
}

pub open spec fn written_target_revision_rule(revision: u64, result: Option<i64>) -> bool {
    &&& (result is Some) <==> revision <= i64::MAX as u64
    &&& (result matches Some(saved) ==> saved as int >= 1
        && saved as int >= revision as int
        && (saved == 1 || saved as int == revision as int))
}

pub open spec fn target_durable_fence_rule(stored: Option<u64>, held: Option<u64>, result: u64) -> bool {
    &&& (stored matches Some(fence) ==> result >= fence)
    &&& (held matches Some(fence) ==> result >= fence)
    &&& (result == 0 || stored == Some(result) || held == Some(result))
}

}
