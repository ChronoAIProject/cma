verus! {

pub open spec fn agent_lease_release_rule(owner: &str, fence: u64, release: LeaseRelease) -> bool {
    match release {
        LeaseRelease::Unowned => owner@.len() == 0,
        LeaseRelease::Unreadable => owner@.len() > 0 && fence > i64::MAX,
        LeaseRelease::Held { fence: held } => owner@.len() > 0 && held as int == fence as int,
    }
}

/// The end that the server stores when its time is `now`.
pub open spec fn stored_end(ended: EndedLease, now: int) -> int {
    let before = now - ended.before_now_ms;
    if before > ended.first_ms { before } else { ended.first_ms as int }
}

pub open spec fn agent_lease_end_rule(ended: EndedLease) -> bool {
    &&& ended.first_ms == 1 && ended.before_now_ms == 1_000
    &&& forall|now: int| now > 1 ==> 0 < #[trigger] stored_end(ended, now) < now
}

pub open spec fn released_phases_rule(phase: OpExecPhase, phases: Seq<OpExecPhase>) -> bool {
    &&& phase is Executing ==> phases =~= seq![OpExecPhase::Executing, OpExecPhase::FencingRollback]
    &&& phase is FencingRollback ==> phases =~= seq![OpExecPhase::FencingRollback]
}

/// The stored fields of a lease that a release reads.
pub ghost struct LeaseRow {
    pub row: Seq<char>,
    pub operation: Seq<char>,
    pub kind: MajorOpKind,
    pub fence: int,
    pub owner: Seq<char>,
    pub deadline_ms: int,
    pub phase: OpExecPhase,
    pub end_type: Seq<char>,
    pub until_ms: int,
}

/// The row that the release selects with these terms at this time of the server.
pub open spec fn lease_selected(held: HeldLease<'_>, row: LeaseRow, now_ms: int) -> bool {
    &&& row.row == held.row@ && row.operation == held.operation@ && row.kind == held.kind
    &&& row.fence == held.fence && row.owner == held.owner@ && row.deadline_ms == held.deadline_ms
    &&& held.phases@.contains(row.phase)
    &&& (row.end_type == held.end_types.0@ || row.end_type == held.end_types.1@) && now_ms < row.until_ms
}

pub open spec fn displaced_lease_rule(named: &str, lease: &LeaseObservation<'_>, fence: i64, held: HeldLease<'_>) -> bool {
    forall |row: LeaseRow, now_ms: int| #[trigger] lease_selected(held, row, now_ms) <==> {
        &&& row.row == named@ && row.operation == lease.id@ && row.kind == lease.kind
        &&& row.fence == fence && row.owner == lease.owner@ && row.deadline_ms == lease.deadline_ms
        &&& row.phase is FencingRollback || lease.phase is Executing
        &&& (row.end_type == "int"@ || row.end_type == "long"@) && now_ms < row.until_ms
    }
}

}
