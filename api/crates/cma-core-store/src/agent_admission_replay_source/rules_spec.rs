verus! {

pub open spec fn admission_replay_source_rule(read: ReplayRead, plan: ReplaySourcePlan) -> bool {
    match plan {
        ReplaySourcePlan::Transaction => read == ReplayRead::Transaction,
        ReplaySourcePlan::SnapshotQuarantine => read == ReplayRead::Snapshot,
        ReplaySourcePlan::SnapshotReportOnly => read == ReplayRead::UncertainSnapshot,
    }
}

pub open spec fn admission_replay_scan_rule(plan: ReplaySourcePlan, scan: ReplayScan) -> bool {
    &&& (scan.snapshot <==> plan != ReplaySourcePlan::Transaction)
    &&& (plan == ReplaySourcePlan::SnapshotReportOnly ==> scan.caller == ScanCaller::UnknownCommitProof)
    &&& (plan == ReplaySourcePlan::SnapshotReportOnly ==> scan.failure_policy == IntegrityFailurePolicy::ReportOnly)
    &&& (plan != ReplaySourcePlan::SnapshotReportOnly ==> scan.caller == ScanCaller::CommandAdmission)
    &&& (plan != ReplaySourcePlan::SnapshotReportOnly ==> scan.failure_policy == IntegrityFailurePolicy::Quarantine)
}

pub open spec fn admission_replay_first_rule<T>(first: Option<T>, observed: T, result: Option<T>) -> bool {
    &&& result.is_some()
    &&& (first.is_some() ==> result == first)
    &&& (first.is_none() ==> result == Some(observed))
}

}
