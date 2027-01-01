verus! {

pub open spec fn interruption_validation_rule(
    detected_at: Option<u64>,
    memory_limit_mib: u32,
    result: Result<(), crate::SandboxModelError>,
) -> bool {
    match result {
        Ok(()) => detected_at is Some && memory_limit_mib > 0,
        Err(crate::SandboxModelError::InvalidValue { field }) =>
            (detected_at is None || memory_limit_mib == 0) && field@ == "sandbox.interruption"@,
        _ => false,
    }
}

} // verus!
