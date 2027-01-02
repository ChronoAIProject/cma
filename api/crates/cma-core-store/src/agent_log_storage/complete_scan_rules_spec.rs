verus! {

pub open spec fn complete_scan_quarantine_rule(
    policy: IntegrityFailurePolicy, failure: Failure, stage: AuditStage, quarantine: bool,
) -> bool {
    quarantine <==> ((policy is Quarantine) && match stage {
        AuditStage::TrustedPrefix => failure is Corrupt,
        AuditStage::Structural { visitor_failed } =>
            !visitor_failed && (failure is Corrupt || failure is Conflict || failure is Capacity),
    })
}

pub open spec fn complete_scan_failure_rule(error: Option<StoreErrorName>, failure: Failure) -> bool {
    &&& (failure is Corrupt <==> error == Some(StoreErrorName::Corrupt))
    &&& (failure is Conflict <==> error == Some(StoreErrorName::SequenceConflict))
    &&& (failure is Capacity <==> error == Some(StoreErrorName::AgentLogCapacityExceeded))
}

}
