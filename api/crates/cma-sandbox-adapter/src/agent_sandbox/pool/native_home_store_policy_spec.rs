verus! {

pub open spec fn native_home_route_rule(
    native: bool, scope: Option<&str>, native_scope: &str, legacy_scope: Option<&str>,
    result: NativeHomeRoute,
) -> bool {
    let native_match = match scope { Some(current) => current@ == native_scope@, None => false };
    let legacy_match = match (scope, legacy_scope) {
        (None, _) => true,
        (Some(current), Some(legacy)) => current@ == legacy@,
        (Some(_), None) => false,
    };
    match result {
        NativeHomeRoute::Native => native && native_match,
        NativeHomeRoute::ForeignNative => native && !native_match,
        NativeHomeRoute::Legacy => !native && legacy_match,
        NativeHomeRoute::ForeignLegacy => !native && !legacy_match,
    }
}

pub open spec fn native_home_accepts_scope_rule(
    scope: &str, native: &str, legacy: Option<&str>, result: bool,
) -> bool {
    result <==> scope@ == native@ || match legacy {
        Some(legacy) => scope@ == legacy@,
        None => false,
    }
}

pub open spec fn native_home_absence_step_rule(
    stage: NamedHomeStage, observed: bool, result: NamedHomeProgress,
) -> bool {
    match result {
        NamedHomeProgress::Pending => observed,
        NamedHomeProgress::ReadMember => !observed && stage is Claim,
        NamedHomeProgress::ReadVolume => !observed && stage is Member,
        NamedHomeProgress::Absent => !observed && stage is Volume,
    }
}

pub open spec fn native_home_members_absent_rule(remaining: usize, result: bool) -> bool {
    result <==> remaining == 0
}

pub open spec fn native_home_inventory_state_rule(
    observed_match: Option<bool>, result: ReceiptlessHomeState,
) -> bool {
    match result {
        ReceiptlessHomeState::NeedReceipt => observed_match is None,
        ReceiptlessHomeState::ClaimPending => observed_match == Some(true),
        ReceiptlessHomeState::Absent => observed_match == Some(false),
    }
}

pub open spec fn native_home_resource_rule(name: &str, result: bool) -> bool {
    result <==> name@ == "sandboxes"@
}

pub open spec fn native_home_no_receipt_needs_inventory_rule(zero_list: bool, result: bool) -> bool {
    result <==> !zero_list
}

}
