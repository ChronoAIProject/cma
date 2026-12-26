verus! {
// CoreError::code is the stable public projection. The stored message is irrelevant.
// Admission capacity is special because the caller needs the particular resource.
pub open spec fn error_code(error: &CoreError, code: &str) -> bool {
    &&& (error is AdmissionPaused) == (code@ == "admission_paused"@)
    &&& (error is AdmissionCeilingsWritesUnavailable) == (code@ == "admission_ceilings_writes_unavailable"@)
    &&& (error is AdmissionControlWritesUnavailable) == (code@ == "admission_control_writes_unavailable"@)
    &&& (error is ModelBudgetWritesUnavailable) == (code@ == "model_budget_writes_unavailable"@)
    &&& (error is Forbidden) == (code@ == "forbidden"@)
    &&& (error is InvalidRequest) == (code@ == "invalid_request"@)
    &&& (error is InvalidState) == (code@ == "invalid_state"@)
    &&& (error is RuntimeUnavailable) == (code@ == "runtime_unavailable"@)
    &&& (error is RuntimeRefused) == (code@ == "runtime_refused"@)
    &&& (error is ServiceNotGranted) == (code@ == "service_not_granted"@)
    &&& (error is ServiceCatalogUnavailable) == (code@ == "service_catalogue_unavailable"@)
    &&& (error is SkillCatalogUnavailable) == (code@ == "skill_catalogue_unavailable"@)
    &&& (error is InvalidPressurePolicy) == (code@ == "invalid_pressure_policy"@)
    &&& (error is AdmissionCapacity) ==> match error { CoreError::AdmissionCapacity(k) => match k {
        crate::admission::CapacityKind::Registrations => code@ == "registration_closed"@,
        crate::admission::CapacityKind::RetainedHomes => code@ == "sandbox_capacity_unavailable"@,
        crate::admission::CapacityKind::ActiveSessions => code@ == "session_capacity_unavailable"@,
    }, _ => false }
}
}
