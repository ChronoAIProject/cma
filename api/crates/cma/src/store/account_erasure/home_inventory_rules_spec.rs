verus! {

pub open spec fn native_inventory_enabled_rule(enabled: Option<bool>, native: bool) -> bool {
    native <==> enabled == Some(true)
}

pub open spec fn native_census_required_rule(scope: usize, required: bool) -> bool {
    required <==> scope > 0
}

pub open spec fn inventory_clear_rule(present: usize, clear: bool) -> bool {
    clear <==> present == 0
}

pub open spec fn listed_home_applies_rule(scoped_sandbox: bool, known_volume: bool, applies: bool) -> bool {
    applies <==> scoped_sandbox || known_volume
}

pub open spec fn allocation_probe_rule(native_inventory: bool, native_home: bool, probe: AllocationProbe) -> bool {
    match probe {
        AllocationProbe::ConfirmExact => native_home,
        AllocationProbe::Unproven => native_inventory && !native_home,
        AllocationProbe::Skip => !native_inventory && !native_home,
    }
}

}
