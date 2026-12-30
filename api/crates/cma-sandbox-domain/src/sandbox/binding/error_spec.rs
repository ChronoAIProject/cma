verus! {

pub open spec fn binding_store_error_rule(
    input: SandboxStoreError, output: Result<BindingError, SandboxStoreError>,
) -> bool {
    match input {
        SandboxStoreError::AdmissionPaused => output is Ok && output->Ok_0 is AdmissionPaused,
        SandboxStoreError::GlobalCapacityReached => output is Ok && output->Ok_0 is GlobalCapacityReached,
        SandboxStoreError::NotFound => output is Ok && output->Ok_0 is NotFound,
        SandboxStoreError::Conflict | SandboxStoreError::Duplicate =>
            output is Ok && output->Ok_0 is Conflict,
        SandboxStoreError::Corrupt(detail) => match output {
            Ok(BindingError::Corrupt(retained)) => retained@ == detail@,
            _ => false,
        },
        other => output is Err && output->Err_0 == other,
    }
}

pub open spec fn binding_core_error_rule(
    input: CoreError, output: Result<BindingError, CoreError>,
) -> bool {
    match input {
        CoreError::AdmissionPaused => output is Ok && output->Ok_0 is AdmissionPaused,
        CoreError::AdmissionCapacity(CapacityKind::RetainedHomes) =>
            output is Ok && output->Ok_0 is GlobalCapacityReached,
        CoreError::InvalidRequest(detail) => match output {
            Ok(BindingError::InvalidRequest(retained)) => retained@ == detail@,
            _ => false,
        },
        CoreError::InvalidState(_) => output is Ok && output->Ok_0 is Conflict,
        other => output is Err && output->Err_0 == other,
    }
}

}
