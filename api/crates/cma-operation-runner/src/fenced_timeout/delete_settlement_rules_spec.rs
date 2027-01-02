verus! {
use cma_sandbox_domain::lease::{
    lease_facts, lease_reacquire_rule, lease_renew_rule, lease_takeover_rule,
};

pub open spec fn agent_delete_lease_write_rule(
    store: DeleteClaimStore, incumbent: &ActiveOpLease, member: Seq<char>,
    now_ms: i64, duration_ms: i64, write: DeleteLeaseWrite<'_>,
) -> bool {
    let fields = lease_facts(incumbent);
    let origin = match fields.3 { Some(origin) => origin, None => fields.2 };
    let unclaimed = fields.4 == "unclaimed"@;
    let first = !(store is Mongo) || (fields.5 == 0 && origin == fields.2 && fields.7 is Executing);
    let expiry = now_ms as int + duration_ms as int;
    let assignable = first && i64::MIN <= expiry <= i64::MAX;
    if unclaimed {
        if assignable {
            write matches DeleteLeaseWrite::Assign { retained, member: chosen, expires_ms }
                && *retained == *incumbent && chosen@ == member && expires_ms as int == expiry
        } else {
            write is Invalid
        }
    } else if now_ms < fields.5 && (!(store is Mongo) || fields.4 != member) {
        write is Hold
    } else {
        let replacement = match write {
            DeleteLeaseWrite::Replace(lease) => Some(lease),
            _ => None,
        };
        &&& (write is Replace || write is Hold)
        &&& if now_ms < fields.5 {
            lease_renew_rule(incumbent, now_ms, replacement)
        } else if fields.4 == member {
            lease_reacquire_rule(incumbent, now_ms, replacement)
        } else {
            lease_takeover_rule(incumbent, member, now_ms, replacement)
        }
    }
}

pub open spec fn agent_delete_memory_due_rule(
    status: AgentStatus, fence: u64, ready: &str, lease: &LeaseObservation<'_>,
    now: &str, now_ms: i64, due: bool,
) -> bool {
    let fresh = lease.owner@ == "unclaimed"@;
    let timing = (fresh && lease.phase is Executing && lease.origin == fence)
        || (!fresh && now_ms >= lease.until_ms);
    let ready_stamp = !crate::writer::lexically_before(
        vstd::utf8::encode_utf8(now@), vstd::utf8::encode_utf8(ready@),
    );
    due == (status is Deleting && lease.kind is DeleteAgent
        && fence > 0 && lease.fence == fence && ready_stamp && timing)
}

pub open spec fn agent_delete_memory_custody_rule(
    custody: DeleteMemoryCustody<'_>, result: Result<&ActiveOpLease, DeleteMemoryRefusal>,
) -> bool {
    let exact_lineage = custody.worktree_revision > 0
        && custody.worktree.worktree@ == custody.expected.worktree@
        && custody.worktree.workspace@ == custody.expected.workspace@
        && custody.worktree.sandbox@ == custody.expected.sandbox@
        && custody.worktree.owner@ == custody.expected.owner@
        && (custody.worktree.agent matches Some(agent)
            && (custody.expected.agent matches Some(expected) && agent@ == expected@));
    let custody_matches = custody.status is Deleting && custody.revision == custody.expected_revision
        && custody.fence > 0 && custody.fence == custody.recorded_fence && exact_lineage;
    let holds_at_publication = custody.appended matches Some(at)
        && (custody.updated matches Some(updated) && updated <= at)
        && at as int * 1_000 <= i64::MAX
        && (custody.lease matches Some(lease) && {
            let fields = lease_facts(lease);
            fields.1 is DeleteAgent && fields.7 is Executing
                && fields.2 == custody.fence && fields.4 == custody.holder@
                && at as int * 1_000 < fields.5 as int
        });
    if custody.actual_seq != custody.recorded_seq {
        result == Err(DeleteMemoryRefusal::Sequence)
    } else if custody_matches && holds_at_publication {
        result matches Ok(lease) && custody.lease == Some(lease)
    } else {
        result == Err(DeleteMemoryRefusal::Conflict)
    }
}

pub open spec fn agent_delete_memory_receipt_rule(
    receipt: DeleteMemoryReceipt<'_>, fence: u64, slot: &str, operation: &str, allowed: bool,
) -> bool {
    allowed == (receipt.authority_fence == fence && receipt.slot@ == slot@
        && receipt.operation@ == operation@ && receipt.active_turn is None)
}

pub open spec fn agent_delete_memory_sequence_rule(last: u64, next: Option<u64>) -> bool {
    &&& (next is None <==> last == u64::MAX)
    &&& (next matches Some(seq) ==> seq as int == last as int + 1)
}

#[verifier::prophetic]
pub open spec fn agent_delete_one_projection_answer<'a, T, E, V>(
    observed: &'a T, expected: &'a T, equal: E, valid: V,
) -> bool
where
    E: Fn(&'a T, &'a T) -> bool,
    V: Fn(&'a T) -> bool,
{
    &&& forall |first: bool, second: bool|
        #[trigger] equal.ensures((observed, expected), first)
        && #[trigger] equal.ensures((observed, expected), second) ==> first == second
    &&& forall |first: bool, second: bool|
        #[trigger] valid.ensures((expected,), first)
        && #[trigger] valid.ensures((expected,), second) ==> first == second
}

#[verifier::prophetic]
pub open spec fn agent_delete_memory_projection_rule<'a, T, E, V>(
    observed: &'a T, expected: &'a T, equal: E, valid: V, accepted: bool,
) -> bool
where
    E: Fn(&'a T, &'a T) -> bool,
    V: Fn(&'a T) -> bool,
{
    accepted <==> exists |same: bool, well_formed: bool|
        #[trigger] equal.ensures((observed, expected), same)
        && #[trigger] valid.ensures((expected,), well_formed)
        && same && well_formed
}

pub open spec fn agent_delete_memory_witness_rule(current: AgentStatus, next: AgentStatus, record: bool) -> bool {
    record == (current is Deleting && next is Deleted)
}

pub open spec fn agent_delete_memory_witness_evidence_rule(
    observed: DeleteWitnessCheck<'_>, exact: bool,
) -> bool {
    match observed {
        DeleteWitnessCheck::Agent { previous, terminal, claim, terminal_fence } => {
            let record = lease_facts(claim);
            exact == (
                previous.status is Deleting && terminal.status is Deleted
                && (previous.lease matches Some(stored)
                    && lease_facts(stored) == lease_facts(claim))
                && terminal.lease is None
                && terminal.revision as int == previous.revision as int + 1
                && (terminal.worktree@, terminal.parents.workspace@, terminal.parents.sandbox@,
                    terminal.parents.owner@) == (previous.worktree@, previous.parents.workspace@,
                    previous.parents.sandbox@, previous.parents.owner@)
                && record.1 is DeleteAgent && record.7 is Executing
                && record.2 > 0 && record.0.len() > 0 && record.2 == terminal_fence
            )
        },
        DeleteWitnessCheck::Log { observed, agent, sequence, deleted_at } => {
            exact == (observed matches Some(log)
                && (log.agent@, log.sequence) == (agent@, sequence)
                && log.deleted && (deleted_at matches Some(at) && at@ == log.appended_at@))
        },
        DeleteWitnessCheck::Worktree { status, agent, expected_agent, parents, expected_parents } => {
            exact == (status is Removed && (agent matches Some(agent) && agent@ == expected_agent@)
                && (parents.workspace@, parents.sandbox@, parents.owner@)
                    == (expected_parents.workspace@, expected_parents.sandbox@, expected_parents.owner@))
        },
    }
}

} // verus!
