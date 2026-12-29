use cma_sandbox_domain::lease::{
    admission_terms, admission_terms_result, budget_seconds, budget_seconds_result, custody_terms,
    custody_terms_result, lease_expiry, lease_expiry_result, next_fence, next_fence_result,
    origin_fence, origin_fence_result, renewed_expiry, renewed_expiry_result, same_renewal,
    same_renewal_result, ActiveOpLease, MajorOpKind, OpExecPhase,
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

fn first_turn(op: String, owner: String) -> (lease: ActiveOpLease)
    requires op@.len() > 0, owner@.len() > 0,
    ensures cma_sandbox_domain::lease::lease_facts(&lease)
        == (op@, MajorOpKind::Turn, 1_u64, None, owner@, 5_007_i64, 5_007_i64, OpExecPhase::Executing),
{
    ActiveOpLease::successor(None, op, MajorOpKind::Turn, owner, 7).unwrap()
}

pub fn check_lease_successor(op: String, member: String)
    requires op@.len() > 0, member@.len() > 0,
{
    use cma_sandbox_domain::lease::lease_facts;
    let ghost op_text = op@;
    let ghost member_text = member@;
    let result = ActiveOpLease::successor(None, op, MajorOpKind::Turn, member, 7);
    assert(result is Some); // checks lease_successor_rule with check_lease_successor in lease_cases::admission_uses_the_next_signed_fence_and_rejects_overflow
    assert(lease_facts(&result->Some_0)
        == (op_text, MajorOpKind::Turn, 1_u64, None, member_text, 5_007_i64, 5_007_i64, OpExecPhase::Executing));
}

pub fn check_lease_renew(op: String, owner: String)
    requires op@.len() > 0, owner@.len() > 0,
{
    use cma_sandbox_domain::lease::lease_facts;
    let ghost op_text = op@;
    let ghost owner_text = owner@;
    let incumbent = first_turn(op, owner);
    let result = incumbent.renew(8);
    assert(result is Some); // checks lease_renew_rule with check_lease_renew in lease_cases::renewal_keeps_the_numbered_identity_and_checks_both_clock_edges
    assert(lease_facts(&result->Some_0)
        == (op_text, MajorOpKind::Turn, 1_u64, None, owner_text, 5_008_i64, 5_007_i64, OpExecPhase::Executing));
}

pub fn check_lease_takeover(op: String, owner: String, member: String)
    requires op@.len() > 0, owner@.len() > 0, member@.len() > 0, owner@ != member@,
{
    use cma_sandbox_domain::lease::lease_facts;
    let ghost op_text = op@;
    let ghost member_text = member@;
    let incumbent = first_turn(op, owner);
    let result = incumbent.take_over(member, 11);
    assert(result is Some); // checks lease_takeover_rule with check_lease_takeover in lease_cases::custody_advance_distinguishes_handoff_and_same_member_expiry
    assert(lease_facts(&result->Some_0)
        == (op_text, MajorOpKind::Turn, 2_u64, Some(1_u64), member_text, 5_011_i64, 5_007_i64, OpExecPhase::Executing));
}

pub fn check_lease_reacquire(op: String, owner: String)
    requires op@.len() > 0, owner@.len() > 0,
{
    use cma_sandbox_domain::lease::lease_facts;
    let ghost owner_text = owner@;
    let incumbent = first_turn(op, owner);
    let result = incumbent.reacquire_expired(5_007);
    assert(result is Some); // checks lease_reacquire_rule with check_lease_reacquire in lease_cases::custody_advance_distinguishes_handoff_and_same_member_expiry
    let ghost renewed = lease_facts(&result->Some_0);
    assert(renewed.2 == 2 && renewed.4 == owner_text && renewed.5 == 10_007);
}

pub fn check_lease_custody(op: String, owner: String)
    requires op@.len() > 0, owner@.len() > 0,
{
    use cma_sandbox_domain::lease::lease_facts;
    let ghost op_text = op@;
    let ghost owner_text = owner@;
    let incumbent = first_turn(op, owner);
    let result = incumbent.reacquire_expired(5_007);
    assert(result is Some); // checks lease_custody_rule with check_lease_custody in lease_cases::custody_advance_distinguishes_handoff_and_same_member_expiry
    assert(lease_facts(&result->Some_0)
        == (op_text, MajorOpKind::Turn, 2_u64, Some(1_u64), owner_text, 10_007_i64, 5_007_i64, OpExecPhase::Executing));
}

pub fn check_lease_renews(earlier: &ActiveOpLease, current: &ActiveOpLease) {
    use cma_sandbox_domain::lease::lease_facts;
    let result = current.renews(earlier);
    let ghost old = lease_facts(earlier);
    let ghost new = lease_facts(current);
    let ghost same_identity = new.0 == old.0 && new.1 == old.1 && new.2 == old.2
        && new.3 == old.3 && new.4 == old.4 && new.6 == old.6 && new.7 == old.7;
    assert(result == (same_identity && new.5 >= old.5)); // checks lease_renews_rule with check_lease_renews in lease_cases::renewal_equivalence_compares_every_field_except_a_longer_expiry
}

pub fn check_lease_origin(incumbent: &ActiveOpLease) {
    use cma_sandbox_domain::lease::lease_facts;
    let origin = incumbent.originating_fence();
    let ghost facts = lease_facts(incumbent);
    assert(origin == match facts.3 { Some(fence) => fence, None => facts.2 }); // checks lease_origin_rule with check_lease_origin in lease_cases::lease_codec_keeps_required_fields_and_optional_origin
}

pub fn check_lease_identity(op: String, owner: String)
    requires op@.len() > 0, owner@.len() > 0,
{
    use cma_sandbox_domain::lease::lease_identity_rule;
    let ghost op_text = op@;
    let ghost owner_text = owner@;
    let incumbent = first_turn(op.clone(), owner.clone());
    let op_id = op.as_str();
    let member = owner.as_str();
    assert(op_id@ == op_text && member@ == owner_text);
    let ghost identity = (op_id, MajorOpKind::Turn, 1_u64, None, member, 5_007_i64, OpExecPhase::Executing);
    assert(lease_identity_rule(&incumbent, identity)); // checks lease_identity_rule with check_lease_identity in lease_cases::renewal_equivalence_compares_every_field_except_a_longer_expiry
}

}
