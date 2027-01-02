verus! {

/// The question was asked, and its answer is yes.
pub open spec fn yes(answer: Option<bool>) -> bool {
    answer is Some && answer->Some_0
}

/// The question was asked, and its answer is no.
pub open spec fn no(answer: Option<bool>) -> bool {
    answer is Some && !answer->Some_0
}

pub open spec fn startup_scope_rule(scope: &ClaimScope<'_>, protocol: u32, unclaimed: &str, admitted: bool) -> bool {
    admitted <==> {
        &&& scope.placed
        &&& scope.protocol == protocol
        &&& scope.member@ != ""@
        &&& scope.member@ != unclaimed@
        &&& scope.local is Some ==> scope.local->Some_0@ == scope.member@
    }
}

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
            &&& admitted && i64::MIN <= now_ms + duration_ms <= i64::MAX
            &&& (budget_ms matches Some(budget_ms) && !(i64::MIN <= now_ms + budget_ms <= i64::MAX))
        },
    }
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

pub open spec fn startup_lease_change_rule(
    custody: ClaimCustody, lease: &UnclaimedLease, now_ms: i64, duration_ms: i64, budget_ms: i64,
    change: Result<LeaseChange, AssignRefusal>,
) -> bool {
    let budget = if custody is Waited { Some(budget_ms) } else { None };
    match custody {
        ClaimCustody::Own => change == Ok::<LeaseChange, AssignRefusal>(LeaseChange::Reacquire),
        ClaimCustody::Other => change == Ok::<LeaseChange, AssignRefusal>(LeaseChange::TakeOver),
        _ => {
            ||| change matches Ok(LeaseChange::Assign { until_ms, deadline_ms })
                && assigned_terms_rule(lease, now_ms, duration_ms, budget, Ok((until_ms, deadline_ms)))
            ||| change matches Err(refusal) && assigned_terms_rule(lease, now_ms, duration_ms, budget, Err(refusal))
        },
    }
}

pub open spec fn startup_first_observation_rule(first: Option<(bool, i64)>, custody: ClaimCustody, now_ms: i64, stands: bool) -> bool {
    stands <==> (first matches Some((same_lease, deadline_ms)) ==> same_lease && (custody is Waited || now_ms < deadline_ms))
}

/// The row is there, it is open, and its parents were found.
pub open spec fn startup_is_open<R, P, C, L, F>(facts: &ClaimFacts<'_, R, P, C, L, F>) -> bool {
    &&& facts.startup matches Some(Some(_))
    &&& facts.access is Expired || facts.access is EndedMember && yes(facts.member_ended)
    &&& facts.parents matches Some(Some(_))
}

/// The open startup is the observed one, and its command, its receiver and its Worktree let it start.
pub open spec fn startup_may_start<R, P, C, L, F>(facts: &ClaimFacts<'_, R, P, C, L, F>) -> bool {
    &&& startup_is_open(facts) && yes(facts.observed) && facts.retry_admitted
    &&& facts.first_command matches Some((_, true))
    &&& yes(facts.receiver) && facts.worktree_unstarted
}

/// The startup that may start is pinned and has its new lease, past its park.
pub open spec fn startup_is_ready_to_write<R, P, C, L, F>(facts: &ClaimFacts<'_, R, P, C, L, F>) -> bool {
    &&& startup_may_start(facts) && yes(facts.parents_pinned) && yes(facts.claim_pinned)
    &&& facts.lease is Some && (facts.park is Some ==> yes(facts.past_park) && facts.owner_named)
}

pub open spec fn startup_claim_step_rule<R, P, C, L, F>(facts: &ClaimFacts<'_, R, P, C, L, F>, step: ClaimStep<'_, R, P, C, L, F>) -> bool {
    let row = facts.startup->Some_0->Some_0;
    let parents = facts.parents->Some_0->Some_0;
    let command = facts.first_command->Some_0;
    let lease = facts.lease->Some_0;
    if facts.startup is None {
        step is ReadStartup
    } else if facts.startup->Some_0 is None || facts.access is Refused {
        step is Refused
    } else if facts.access is EndedMember && facts.member_ended is None {
        step == ClaimStep::<R, P, C, L, F>::ReadMember(row)
    } else if facts.access is EndedMember && no(facts.member_ended) {
        step is Refused
    } else if facts.parents is None {
        step == ClaimStep::<R, P, C, L, F>::ReadParents(row)
    } else if facts.parents->Some_0 is None {
        step is Refused
    } else if facts.observed is None {
        step == ClaimStep::<R, P, C, L, F>::Observe(row, parents)
    } else if no(facts.observed) || !facts.retry_admitted {
        step is Refused
    } else if facts.first_command is None {
        step == ClaimStep::<R, P, C, L, F>::ReadFirstCommand(row)
    } else if !command.1 {
        step is Refused
    } else if facts.receiver is None {
        step == ClaimStep::<R, P, C, L, F>::FenceReceiver(row)
    } else if no(facts.receiver) || !facts.worktree_unstarted {
        step is Refused
    } else if facts.parents_pinned is None {
        step == ClaimStep::<R, P, C, L, F>::PinParents(parents)
    } else if no(facts.parents_pinned) {
        step is Refused
    } else if facts.claim_pinned is None {
        step == ClaimStep::<R, P, C, L, F>::PinClaim(row)
    } else if no(facts.claim_pinned) {
        step is Refused
    } else if facts.lease is None {
        step == ClaimStep::<R, P, C, L, F>::ChangeLease(row)
    } else if facts.park is Some && facts.past_park is None {
        step == ClaimStep::<R, P, C, L, F>::ReadPark(facts.park->Some_0, row, parents, lease)
    } else if facts.park is Some && no(facts.past_park) {
        step is Refused
    } else if facts.park is Some && !facts.owner_named {
        step == ClaimStep::<R, P, C, L, F>::NameOwner(row)
    } else if no(facts.written) {
        step is Refused
    } else if facts.written is Some {
        step == ClaimStep::<R, P, C, L, F>::Claimed(row, parents, command.0, lease)
    } else if facts.custody is First || facts.custody is Waited {
        step == ClaimStep::<R, P, C, L, F>::AssignMember(row, lease)
    } else {
        step == ClaimStep::<R, P, C, L, F>::ReplaceLease(row, lease)
    }
}

}
