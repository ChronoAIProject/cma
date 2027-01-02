verus! {

pub open spec fn legacy_recovery_coordinates_rule(coordinates: LegacyRecoveryCoordinates<'_>, eligible: bool) -> bool {
    eligible <==> {
        &&& coordinates.status is Failed
        &&& !(coordinates.has_runtime || coordinates.has_operation || coordinates.has_work_lease)
        &&& coordinates.failure_class matches Some(class) && class@ == "provisioning_failed"@
        &&& !(coordinates.has_failed_provision || coordinates.has_runtime_provision
            || coordinates.has_home_recovery || coordinates.has_checkpoint
            || coordinates.has_recovery || coordinates.recovery_attempted)
        &&& coordinates.suspended_generation matches Some(generation)
            && 0 < generation < coordinates.high_water
    }
}

}
