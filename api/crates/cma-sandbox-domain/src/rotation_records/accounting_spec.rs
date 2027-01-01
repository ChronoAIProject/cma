use cma_types::clock::utc_text_result;

verus! {

pub open spec fn rotation_accounting_error() -> SandboxModelError {
    SandboxModelError::InvalidValue { field: "sandbox.rotation.accounting" }
}

pub open spec fn stored_rotation_accounting_valid(rotations: u32, previous: Option<&str>) -> bool {
    (rotations == 0) == (previous is None)
        && (previous is Some ==> !utc_text_result(previous->0, None))
}

pub open spec fn stored_rotation_accounting_rule(
    rotations: u32, previous: Option<&str>, result: Result<(), SandboxModelError>,
) -> bool {
    result == if stored_rotation_accounting_valid(rotations, previous) {
        Ok(())
    } else {
        Err(rotation_accounting_error())
    }
}

pub open spec fn rotation_boundary_moves_backward(previous: &str, boundary: &str) -> bool {
    exists |prior: u64, current: u64|
        #[trigger] utc_text_result(previous, Some(prior))
            && #[trigger] utc_text_result(boundary, Some(current))
            && prior > current
}

pub open spec fn next_rotation_count_rule(
    rotations: u32, previous: Option<&str>, boundary: &str,
    result: Result<Option<u32>, SandboxModelError>,
) -> bool {
    if !stored_rotation_accounting_valid(rotations, previous) || utc_text_result(boundary, None) {
        result == Err(rotation_accounting_error())
    } else if previous is Some && previous->0@ == boundary@ {
        result == Ok(None)
    } else if (previous is Some && rotation_boundary_moves_backward(previous->0, boundary))
        || rotations == u32::MAX {
        result == Err(rotation_accounting_error())
    } else {
        result == Ok(Some((rotations + 1) as u32))
    }
}

}
