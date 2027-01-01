#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_home_store_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeHomeRoute {
    Native,
    Legacy,
    ForeignNative,
    ForeignLegacy,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_route_rule(native, scope, native_scope, legacy_scope, result)))]
pub fn native_home_route(
    native: bool,
    scope: Option<&str>,
    native_scope: &str,
    legacy_scope: Option<&str>,
) -> NativeHomeRoute {
    if native {
        if matches!(scope, Some(scope) if scope == native_scope) {
            NativeHomeRoute::Native
        } else {
            NativeHomeRoute::ForeignNative
        }
    } else if matches!(scope, Some(scope) if !matches!(legacy_scope, Some(legacy) if legacy == scope))
    {
        NativeHomeRoute::ForeignLegacy
    } else {
        NativeHomeRoute::Legacy
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_accepts_scope_rule(scope, native, legacy, result)))]
pub fn native_home_accepts_scope(scope: &str, native: &str, legacy: Option<&str>) -> bool {
    scope == native || matches!(legacy, Some(legacy) if scope == legacy)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NamedHomeStage {
    Claim,
    Member,
    Volume,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NamedHomeProgress {
    Pending,
    ReadMember,
    ReadVolume,
    Absent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_absence_step_rule(stage, observed, result)))]
pub fn native_home_absence_step(stage: NamedHomeStage, observed: bool) -> NamedHomeProgress {
    if observed {
        return NamedHomeProgress::Pending;
    }
    match stage {
        NamedHomeStage::Claim => NamedHomeProgress::ReadMember,
        NamedHomeStage::Member => NamedHomeProgress::ReadVolume,
        NamedHomeStage::Volume => NamedHomeProgress::Absent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_members_absent_rule(remaining, result)))]
pub fn native_home_members_absent(remaining: usize) -> bool {
    remaining == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReceiptlessHomeState {
    NeedReceipt,
    ClaimPending,
    Absent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_inventory_state_rule(observed_match, result)))]
pub fn native_home_inventory_state(observed_match: Option<bool>) -> ReceiptlessHomeState {
    match observed_match {
        None => ReceiptlessHomeState::NeedReceipt,
        Some(true) => ReceiptlessHomeState::ClaimPending,
        Some(false) => ReceiptlessHomeState::Absent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_resource_rule(name, result)))]
pub fn native_home_resource_is_sandbox(name: &str) -> bool {
    name == "sandboxes"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_home_no_receipt_needs_inventory_rule(zero_list, result)))]
pub fn native_home_no_receipt_needs_inventory(zero_list: bool) -> bool {
    !zero_list
}
