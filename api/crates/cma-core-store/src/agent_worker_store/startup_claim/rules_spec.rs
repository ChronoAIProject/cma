verus! {

pub open spec fn startup_access_rule(
    startup: &StoredStartup<'_>, now_ms: i64, member: &str, unclaimed: &str, access: ClaimAccess,
) -> bool {
    let named = startup.kind is StartAgent && startup.id@ != ""@;
    let ended = startup.until_ms <= now_ms;
    let other = startup.owner@ != member@ && startup.owner@ != unclaimed@ && startup.owner@ != ""@;
    match access {
        ClaimAccess::Refused => !named || !ended && !other,
        ClaimAccess::Expired => named && ended,
        ClaimAccess::EndedMember => named && !ended && other,
    }
}

pub open spec fn startup_candidate_rule(placed: bool, asks: &ClaimMember<'_>, protocol: u32, unclaimed: &str, accepted: bool) -> bool {
    accepted <==> placed && crate::agent_worker_store::skill_claim::rules::skill_member_rule(*asks, protocol, unclaimed, true)
}

pub open spec fn startup_holder_rule(
    owner: &str, member: &str, unclaimed: &str, base_commit: &str, custody: ClaimCustody,
) -> bool {
    match custody {
        ClaimCustody::First => owner@ == unclaimed@ && base_commit@ != ""@,
        ClaimCustody::Waited => owner@ == unclaimed@ && base_commit@ == ""@,
        ClaimCustody::Own => owner@ != unclaimed@ && owner@ == member@,
        ClaimCustody::Other => owner@ != unclaimed@ && owner@ != member@,
    }
}

#[verifier::prophetic]
pub open spec fn startup_observation_rule<L, F: FnOnce(&L, &L) -> bool>(
    first: Option<(&L, i64)>, stored: &L, custody: ClaimCustody, now_ms: i64, equal: F, same: bool,
) -> bool {
    match first {
        None => same,
        Some((first, deadline_ms)) => {
            let in_time = custody is Waited || now_ms < deadline_ms;
            if same {
                equal.ensures((first, stored), true) && in_time
            } else {
                equal.ensures((first, stored), false) || !in_time
            }
        },
    }
}

pub open spec fn startup_retry_rule(retry: bool, untouched: bool, base_commit: &str, admitted: bool) -> bool {
    admitted <==> (retry ==> untouched && base_commit@ == ""@)
}

pub open spec fn first_startup_command_rule(has_command: bool, pending: bool, waits: bool) -> bool {
    waits <==> (has_command ==> pending)
}

pub open spec fn unstarted_worktree_rule(status: WorktreeStatus, unstarted: bool) -> bool {
    unstarted <==> status is Creating
}

pub open spec fn assigned_terms_rule(
    lease: &UnclaimedLease, now_ms: i64, duration_ms: i64, budget_ms: Option<i64>,
    terms: Result<(i64, i64), AssignRefusal>,
) -> bool {
    let admitted = lease.fence != 0 && lease.fence == lease.origin && lease.phase is Executing;
    match terms {
        Ok((until_ms, deadline_ms)) => {
            &&& admitted && until_ms as int == now_ms + duration_ms
            &&& match budget_ms {
                None => deadline_ms == lease.deadline_ms,
                Some(budget_ms) => deadline_ms as int == now_ms + budget_ms,
            }
        },
        Err(AssignRefusal::NotAdmitted) => !admitted,
        Err(AssignRefusal::Lease) => admitted && !(i64::MIN <= now_ms + duration_ms <= i64::MAX),
        Err(AssignRefusal::Deadline) => {
            &&& admitted
            &&& (budget_ms matches Some(budget_ms) && !(i64::MIN <= now_ms + budget_ms <= i64::MAX))
        },
    }
}

pub open spec fn startup_preemption_rule(outcome: PreemptionOutcome, fence: u64, taken: bool) -> bool {
    taken <==> outcome == (PreemptionOutcome::Applied { fence })
}

/// The fields of a stored startup that the claim reads.
pub ghost struct StartupRow<L> {
    pub agent: Seq<char>,
    pub sandbox: Seq<char>,
    pub shard: u16,
    pub status: Seq<char>,
    pub kind: Seq<char>,
    /// Whether the row has a field of this name.
    pub present: spec_fn(Seq<char>) -> bool,
    /// Whether the text of the ready time is not after this text.
    pub ready_by: spec_fn(Seq<char>) -> bool,
    /// The ready time as a date, when it is one.
    pub ready_ms: Option<int>,
    pub owner: Seq<char>,
    pub until_ms: int,
    pub fence: u64,
    pub revision: int,
    pub lease: L,
}

pub open spec fn startup_selected<L>(terms: DueTerms<'_>, row: StartupRow<L>, now_ms: int) -> bool {
    &&& row.agent == terms.agent@ && row.sandbox == terms.sandbox@
    &&& row.shard == terms.shard && terms.served@.contains(row.shard)
    &&& row.status == terms.status@ && row.kind == terms.kind@
    &&& !(row.present)(terms.cleanups.0@) && !(row.present)(terms.cleanups.1@)
    &&& (row.ready_by)(terms.ready_by@) && (row.ready_ms matches Some(ready) && ready <= now_ms)
    &&& row.until_ms <= now_ms || row.owner != terms.closed_owners.0@ && row.owner != terms.closed_owners.1@
    &&& terms.revision matches Some(revision) ==> row.revision == revision
}

pub open spec fn startup_due<L>(asked: &AskedClaim<'_>, unclaimed: &str, row: StartupRow<L>, now_ms: int) -> bool {
    let ready = (row.ready_by)(asked.now@) && (row.ready_ms matches Some(ready) && ready <= now_ms);
    let other = row.owner != asked.member@ && row.owner != unclaimed@;
    &&& row.agent == asked.agent@ && row.sandbox == asked.sandbox@ && row.shard == asked.shard && asked.served@.contains(asked.shard)
    &&& row.status == "starting"@ && row.kind == "start_agent"@
    &&& !(row.present)("owned_workspace_cleanup_admission_v1"@) && !(row.present)("channel_reuse_cleanup_execution"@)
    &&& ready && (row.until_ms <= now_ms || other)
    &&& asked.retry_revision is None || row.revision == asked.retry_revision->Some_0
}

pub open spec fn startup_due_rule(asked: &AskedClaim<'_>, unclaimed: &str, terms: DueTerms<'_>) -> bool {
    forall |row: StartupRow<()>, now_ms: int| #[trigger] startup_selected(terms, row, now_ms) <==> startup_due(asked, unclaimed, row, now_ms)
}

pub open spec fn startup_pinned<L>(pin: StartupPin<'_, L>, row: StartupRow<L>) -> bool {
    &&& row.agent == pin.agent@ && row.status == pin.status@
    &&& row.fence == pin.fence && row.revision == pin.revision && row.lease == pin.lease
}

pub open spec fn startup_claim_pin_rule<L>(agent: &str, fence: u64, revision: i64, lease: L, pin: StartupPin<'_, L>) -> bool {
    &&& pin.counted == 1
    &&& forall |row: StartupRow<L>| #[trigger] startup_pinned(pin, row) <==> {
        &&& row.agent == agent@ && row.status == "starting"@
        &&& row.fence == fence && row.revision == revision && row.lease == lease
    }
}

}
