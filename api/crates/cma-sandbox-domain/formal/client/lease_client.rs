use cma_sandbox_domain::lease::{
    admission_terms, admission_terms_result, budget_seconds, budget_seconds_result, custody_terms,
    custody_terms_result, lease_facts, lease_expiry, lease_expiry_result, next_fence, next_fence_result,
    origin_fence, origin_fence_result, renewed_expiry, renewed_expiry_result, same_renewal,
    same_renewal_result, lease_facts, ActiveOpLease, MajorOpKind, OpExecPhase,
};

verus! {

pub fn check_budget_seconds() {
    let turn = budget_seconds(MajorOpKind::Turn);
    assert(turn == 5); // checks budget_seconds_result with check_budget_seconds in lease_cases::operation_budgets_and_tags_match_retained_contract
    let revival = budget_seconds(MajorOpKind::ReviveSandbox);
    assert(revival == 480);
    assert(budget_seconds_result(MajorOpKind::CreateWorkspace, 180));
    assert(!budget_seconds_result(MajorOpKind::CreateWorkspace, 181));
}

pub fn check_next_fence() {
    let last = next_fence(i64::MAX as u64 - 1);
    assert(last == Some(i64::MAX as u64)); // checks next_fence_result with check_next_fence in lease_cases::admission_uses_the_next_signed_fence_and_rejects_overflow
    let refused = next_fence(i64::MAX as u64);
    assert(refused is None);
    assert(next_fence_result(0, Some(1)));
    assert(next_fence_result((i64::MAX as int - 1) as u64, Some(i64::MAX as u64)));
    assert(next_fence_result(i64::MAX as u64, None));
    assert(!next_fence_result(u64::MAX, Some(0)));
}

pub fn check_lease_expiry() {
    let last = lease_expiry(i64::MAX - 5_000);
    assert(last == Some(i64::MAX)); // checks lease_expiry_result with check_lease_expiry in lease_cases::renewal_keeps_the_numbered_identity_and_checks_both_clock_edges
    let refused = lease_expiry(i64::MAX - 4_999);
    assert(refused is None);
    assert(lease_expiry_result((i64::MAX as int - 5_000) as i64, Some(i64::MAX)));
    assert(lease_expiry_result((i64::MAX as int - 4_999) as i64, None));
    assert(lease_expiry_result(i64::MIN, Some((i64::MIN as int + 5_000) as i64)));
}

pub fn check_admission_terms() {
    proof {
        reveal_strlit(" Op ");
        reveal_strlit(" op ");
        reveal_strlit("member");
        reveal_strlit(" ");
    }
    let first = admission_terms(None, " Op ", MajorOpKind::Turn, "member", 11);
    assert(first == Some((1u64, 5_011i64, 5_011i64))); // checks admission_terms_result with check_admission_terms in lease_cases::admission_uses_the_next_signed_fence_and_rejects_overflow
    let repeated = admission_terms(Some((" Op ", 7)), " Op ", MajorOpKind::Turn, "member", 11);
    assert(repeated is None);
    assert(admission_terms_result(
        Some((" Op ", 7)),
        " op ",
        MajorOpKind::CreateWorkspace,
        " ",
        (i64::MAX as int - 180_000) as i64,
        Some((8, (i64::MAX as int - 175_000) as i64, i64::MAX)),
    ));
    assert(admission_terms_result(
        Some((" Op ", 7)),
        " op ",
        MajorOpKind::CreateWorkspace,
        " ",
        (i64::MAX as int - 179_999) as i64,
        None,
    ));
}

pub fn check_renewed_expiry() {
    let at_expiry = renewed_expiry(10_000, 10_000);
    assert(at_expiry is None); // checks renewed_expiry_result with check_renewed_expiry in lease_cases::renewal_keeps_the_numbered_identity_and_checks_both_clock_edges
    let unchanged = renewed_expiry(10_000, 5_000);
    assert(unchanged == Some(10_000i64));
    assert(renewed_expiry_result(10_000, 4_999, None));
    assert(renewed_expiry_result(10_000, 5_000, Some(10_000)));
    assert(renewed_expiry_result(10_000, 9_999, Some(14_999)));
    assert(renewed_expiry_result(10_000, 10_000, None));
}

pub fn check_custody_terms() {
    proof {
        reveal_strlit(" Member ");
        reveal_strlit(" member ");
    }
    let tied = custody_terms(" Member ", None, 7, 10_000, 10_000);
    assert(tied == Some((8u64, 15_000i64))); // checks custody_terms_result with check_custody_terms in lease_cases::custody_advance_distinguishes_handoff_and_same_member_expiry
    let early = custody_terms(" Member ", None, 7, 10_000, 9_999);
    assert(early is None);
    assert(custody_terms_result(" Member ", Some(" member "), 7, 10_000, 9_999, Some((8, 14_999))));
    assert(custody_terms_result(" Member ", Some(" Member "), 7, 10_000, 10_000, None));
    assert(custody_terms_result(" Member ", None, 7, 10_000, 9_999, None));
    assert(custody_terms_result(" Member ", None, 7, 10_000, 10_000, Some((8, 15_000))));
}

pub fn check_same_renewal() {
    let earlier = ("operation", MajorOpKind::Turn, 7, Some(3u64), "member", 10_000i64, OpExecPhase::Executing);
    let advance = same_renewal(10_000, 10_001, earlier, earlier);
    let equal = same_renewal(10_000, 10_000, earlier, earlier);
    let short = same_renewal(10_001, 10_000, earlier, earlier);
    let different_origin = ("operation", MajorOpKind::Turn, 7, Some(4u64), "member", 10_000i64, OpExecPhase::Executing);
    let wrong = same_renewal(10_000, 10_001, earlier, different_origin);
    assert(advance && equal && !short && !wrong); // checks same_renewal_result with check_same_renewal in lease_cases::renewal_equivalence_compares_every_field_except_a_longer_expiry
    assert(!same_renewal_result(10_000, 10_001, earlier, different_origin, true));
}

pub fn check_origin_fence() {
    let retained = origin_fence(Some(3), 7);
    assert(retained == 3); // checks origin_fence_result with check_origin_fence in lease_cases::lease_codec_keeps_required_fields_and_optional_origin
    let missing = origin_fence(None, 7);
    assert(missing == 7);
    assert(origin_fence_result(Some(0), u64::MAX, 0));
    assert(origin_fence_result(None, 7, 7));
    assert(!origin_fence_result(None, 7, 3));
}

pub fn check_lease_successor(previous: Option<&ActiveOpLease>, op: String, kind: MajorOpKind, member: String, now: i64) {
    use cma_sandbox_domain::lease::lease_facts;
    let ghost op_text = op@;
    let ghost member_text = member@;
    let result = ActiveOpLease::successor(previous, op, kind, member, now);
    if let Some(lease) = result {
        assert(lease_facts(&lease).0 == op_text && lease_facts(&lease).4 == member_text); // checks lease_successor_rule with check_lease_successor in lease_cases::admission_uses_the_next_signed_fence_and_rejects_overflow
        assert(lease_facts(&lease).3 is None && lease_facts(&lease).7 is Executing);
    }
}

pub fn check_lease_admission_successor(
    previous: Option<&ActiveOpLease>, staged: &ActiveOpLease, kind: MajorOpKind,
    op: String, member: String,
)
    requires op@.len() > 0, member@.len() > 0,
{
    let accepted = staged.is_admission_successor(previous, kind);
    let first = ActiveOpLease::successor(None, op, MajorOpKind::PauseSandbox, member, 0);
    assert(first is Some);
    let lease = first.unwrap();
    let first_pause = lease.is_admission_successor(None, MajorOpKind::PauseSandbox);
    let wrong_kind = lease.is_admission_successor(None, MajorOpKind::RetireSandbox);
    let replay = lease.is_admission_successor(Some(&lease), MajorOpKind::PauseSandbox);
    let ghost facts = lease_facts(staged);
    let ghost prior_fence = match previous { Some(prior) => lease_facts(prior).2 as int, None => 0 };
    let ghost exact = accepted ==> facts.1 as u8 == kind as u8 && facts.3 is None
        && facts.7 is Executing && facts.5 >= 5_000 && facts.2 as int == prior_fence + 1;
    assert(first_pause && !wrong_kind && !replay && exact); // checks lease_admission_successor_rule with check_lease_admission_successor in lease_cases::admission_compares_the_exact_first_write_lease
}

pub fn check_lease_renew(incumbent: &ActiveOpLease, now: i64) {
    use cma_sandbox_domain::lease::lease_facts;
    let result = incumbent.renew(now);
    if let Some(renewed) = result {
        let ghost old = lease_facts(incumbent);
        let ghost new = lease_facts(&renewed);
        assert(new.0 == old.0 && new.1 == old.1 && new.2 == old.2 && new.3 == old.3 // checks lease_renew_rule with check_lease_renew in lease_cases::renewal_keeps_the_numbered_identity_and_checks_both_clock_edges
            && new.4 == old.4 && new.6 == old.6 && new.7 == old.7 && new.5 >= old.5);
    }
}

pub fn check_lease_takeover(incumbent: &ActiveOpLease, member: String, now: i64) {
    use cma_sandbox_domain::lease::lease_facts;
    let ghost owner = member@;
    let result = incumbent.take_over(member, now);
    if let Some(lease) = result {
        assert(lease_facts(&lease).4 == owner && lease_facts(&lease).2 > lease_facts(incumbent).2); // checks lease_takeover_rule with check_lease_takeover in lease_cases::custody_advance_distinguishes_handoff_and_same_member_expiry
    }
}

pub fn check_lease_reacquire(incumbent: &ActiveOpLease, now: i64) {
    use cma_sandbox_domain::lease::lease_facts;
    let result = incumbent.reacquire_expired(now);
    if let Some(lease) = result {
        assert(lease_facts(&lease).4 == lease_facts(incumbent).4); // checks lease_reacquire_rule with check_lease_reacquire in lease_cases::custody_advance_distinguishes_handoff_and_same_member_expiry
        assert(now >= lease_facts(incumbent).5);
    }
}

pub fn check_lease_custody(incumbent: &ActiveOpLease, now: i64) {
    use cma_sandbox_domain::lease::{lease_facts, lease_origin_rule};
    let result = incumbent.reacquire_expired(now);
    if let Some(lease) = result {
        let ghost old = lease_facts(incumbent);
        let ghost new = lease_facts(&lease);
        assert(new.0 == old.0 && new.1 == old.1 && new.6 == old.6 && new.7 == old.7);
        assert(new.3 is Some && lease_origin_rule(incumbent, new.3->Some_0)); // checks lease_custody_rule with check_lease_custody in lease_cases::custody_advance_distinguishes_handoff_and_same_member_expiry
    }
}

pub fn check_lease_renews(earlier: &ActiveOpLease, current: &ActiveOpLease) {
    use cma_sandbox_domain::lease::lease_facts;
    let result = current.renews(earlier);
    let ghost old = lease_facts(earlier);
    let ghost new = lease_facts(current);
    assert(result == (new.0 == old.0 && new.1 == old.1 && new.2 == old.2 && new.3 == old.3 // checks lease_renews_rule with check_lease_renews in lease_cases::renewal_equivalence_compares_every_field_except_a_longer_expiry
        && new.4 == old.4 && new.5 >= old.5 && new.6 == old.6 && new.7 == old.7));
}

pub fn check_rollback_confirmation(earlier: &ActiveOpLease, received: &ActiveOpLease)
    requires
        lease_facts(earlier).7 is Executing,
        lease_facts(received).7 is FencingRollback,
        lease_facts(earlier).3 is None,
        lease_facts(received).3 == Some(lease_facts(earlier).2),
{
    let matched = received.confirms_rollback_of(earlier);
    assert(!matched); // checks lease_rollback_confirmation_rule with check_rollback_confirmation in lease_cases::rollback_confirmation_keeps_the_original_raw_fence
    let no_transition = earlier.confirms_rollback_of(earlier);
    assert(!no_transition);
}

pub fn check_exact_rollback_confirmation(earlier: &ActiveOpLease, received: &ActiveOpLease)
    requires
        lease_facts(earlier).7 is Executing,
        lease_facts(received).7 is FencingRollback,
        lease_facts(earlier).0 == lease_facts(received).0,
        lease_facts(earlier).1 == lease_facts(received).1,
        lease_facts(earlier).2 == lease_facts(received).2,
        lease_facts(earlier).3 == lease_facts(received).3,
        lease_facts(earlier).4 == lease_facts(received).4,
        lease_facts(earlier).5 <= lease_facts(received).5,
        lease_facts(earlier).6 == lease_facts(received).6,
{
    let admitted = received.confirms_rollback_of(earlier);
    assert(admitted);
}

pub fn check_lease_origin(incumbent: &ActiveOpLease) {
    use cma_sandbox_domain::lease::lease_facts;
    let origin = incumbent.originating_fence();
    let ghost facts = lease_facts(incumbent);
    assert(origin == match facts.3 { Some(fence) => fence, None => facts.2 }); // checks lease_origin_rule with check_lease_origin in lease_cases::lease_codec_keeps_required_fields_and_optional_origin
}

pub fn check_lease_identity(current: &ActiveOpLease, other_fence: u64)
    requires other_fence != cma_sandbox_domain::lease::lease_facts(current).2,
{
    use cma_sandbox_domain::lease::{lease_facts, lease_identity_rule};
    let observed = current.observe();
    let ghost raw_origin = lease_facts(current).3;
    let ghost changed = (
        observed.id, observed.kind, other_fence, raw_origin,
        observed.owner, observed.deadline_ms, observed.phase,
    );
    assert(!lease_identity_rule(current, changed)); // checks lease_identity_rule with check_lease_identity in lease_cases::renewal_equivalence_compares_every_field_except_a_longer_expiry
}

pub fn check_lease_observation(lease: &ActiveOpLease) {
    use cma_sandbox_domain::lease::lease_facts;
    let observed = lease.observe();
    let ghost stored = lease_facts(lease);
    assert(observed.fence == stored.2 && observed.until_ms == stored.5); // checks lease_observation_rule with check_lease_observation in lease_cases::lease_observation_projects_the_claim_fields
    assert(observed.id@ == stored.0 && observed.kind == stored.1 && observed.owner@ == stored.4);
    assert(observed.deadline_ms == stored.6 && observed.phase == stored.7);
    assert(observed.origin == match stored.3 { Some(first) => first, None => stored.2 });
}

pub fn check_valid_removal(
    status: cma_sandbox_domain::status::WorkspaceStatus, revision: u64,
    lease: &ActiveOpLease, identity: Option<cma_sandbox_domain::lease::RemovalIdentity>,
) {
    use cma_sandbox_domain::lease::{lease_facts, valid_removal, RemovalIdentity};
    use cma_sandbox_domain::status::WorkspaceStatus;
    let refused = valid_removal(WorkspaceStatus::Removing, 7, lease, Some(RemovalIdentity::Revision(8)));
    assert(!refused); // checks valid_removal_rule with check_valid_removal in lease_cases::removal_custody_uses_the_admitted_revision_and_original_fence
    let ghost stored = lease_facts(lease);
    let ghost origin = match stored.3 { Some(first) => first, None => stored.2 };
    let ghost observed = identity;
    let result = valid_removal(status, revision, lease, identity);
    assert(result == (status is Removing && stored.1 is RemoveWorkspace
        && stored.4.len() != 0 && 0 < origin <= stored.2
        && match observed {
            Some(RemovalIdentity::Revision(admitted)) => admitted <= revision,
            Some(RemovalIdentity::PredecessorFence(previous)) => previous as int + 1 == origin as int,
            None => false,
        }));
}

pub fn check_removal_parts(tag: &str, suffix: &[u8], decimal: Option<u64>) {
    use cma_sandbox_domain::lease::{removal_parts, RemovalIdentity};
    let refused = removal_parts("remove", &[48u8, 49u8], Some(1u64));
    assert(refused is None); // checks removal_parts_result with check_removal_parts in lease_cases::removal_id_parts_preserve_canonical_suffix_and_tag
    let admitted = removal_parts("remove", &[49u8], Some(1u64));
    assert(match admitted { Some(RemovalIdentity::Revision(number)) => number == 1, _ => false });
    let result = removal_parts(tag, suffix, decimal);
    let ghost canonical = suffix@.len() != 0 && suffix@[0] != 48 && suffix@[0] != 43;
    assert((result is Some) == (canonical && decimal is Some && (tag@ == "remove"@ || tag@ == "remove-after"@)));
    assert(match result {
        Some(RemovalIdentity::Revision(number)) => tag@ == "remove"@ && decimal == Some(number),
        Some(RemovalIdentity::PredecessorFence(number)) => tag@ == "remove-after"@ && decimal == Some(number),
        None => true,
    });
}

}
