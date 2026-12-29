use cma_operation_runner::ownership::*;

verus! {

pub fn check_owner_identity(admitted: OwnerIdentity<'_>, observed: OwnerIdentity<'_>) {
    let wrong = same_owner(
        OwnerIdentity { protocol: 1, ..admitted },
        OwnerIdentity { protocol: 2, ..admitted },
    );
    assert(!wrong); // checks owner_identity_result with check_owner_identity in ownership::receipt_requires_exact_owner_before_deadline
    let exact = same_owner(admitted, admitted);
    assert(exact);
    let recognized = same_owner(admitted, observed);
    assert(recognized ==> admitted.protocol == observed.protocol);
    assert(recognized ==> admitted.agent_id@ == observed.agent_id@);
    assert(recognized ==> admitted.instance_id@ == observed.instance_id@);
    assert(recognized ==> admitted.epoch == observed.epoch);
}

pub fn check_renewal_receipt(owner: OwnerIdentity<'_>, observed: OwnerIdentity<'_>, expiry: i64) {
    let admitted = OwnerIdentity { epoch: 2, ..owner };
    let stale = OwnerIdentity { epoch: 1, ..owner };
    let both_invalid = renewal_receipt(admitted, stale, 0);
    assert(both_invalid is WrongOwner); // checks renewal_receipt_result with check_renewal_receipt in ownership::receipt_requires_exact_owner_before_deadline
    let deadline_invalid = renewal_receipt(admitted, admitted, 0);
    assert(deadline_invalid is InvalidDeadline);
    let accepted = renewal_receipt(admitted, admitted, 1);
    assert(accepted is Accepted);
    let decision = renewal_receipt(owner, observed, expiry);
    assert(decision is Accepted ==> expiry > 0 && owner.epoch == observed.epoch);
    assert(decision is Accepted ==> owner.instance_id@ == observed.instance_id@);
}

pub fn check_renewal_admission(current: bool, retained: Option<bool>) {
    let refused = renewal_admission(false, Some(true));
    assert(refused is Refuse); // checks renewal_admission_result with check_renewal_admission in ownership::admission_reuses_only_when_authority_is_current
    let start = renewal_admission(true, None);
    assert(start is Start);
    let reuse = renewal_admission(true, Some(false));
    assert(reuse is Reuse);
    let replace = renewal_admission(true, Some(true));
    assert(replace is Replace);
    let decision = renewal_admission(current, retained);
    assert(!current ==> decision is Refuse);
    assert(decision is Replace ==> retained == Some(true));
    assert(decision is Start ==> retained is None);
}

pub fn check_renewal_lifetime(sample_ms: i64, expires_ms: i64) {
    let at_cutoff = renewal_lifetime_ms(100, 100);
    assert(at_cutoff is None); // checks renewal_lifetime_result with check_renewal_lifetime in ownership::lifetime_requires_positive_representable_difference
    let positive = renewal_lifetime_ms(99, 100);
    assert(positive == Some(1));
    let observed = renewal_lifetime_ms(sample_ms, expires_ms);
    assert(observed matches Some(lifetime) ==> lifetime > 0 && lifetime <= i64::MAX as u64);
    assert(observed matches Some(lifetime) ==> sample_ms as int + lifetime as int == expires_ms as int);
}

pub fn check_local_renewal<Deadline>(current: bool, supplied: Option<Deadline>) {
    let terminal = local_renewal(false, Some(101u64));
    assert(terminal is Preserve); // checks local_renewal_result with check_local_renewal in ownership::local_renewal_preserves_terminal_authority
    let live = local_renewal(true, Some(101u64));
    assert(live == LocalRenewal::SetDeadline(101u64));
    let due = local_renewal::<u64>(true, None);
    assert(due is Revoke);
    let decision = local_renewal(current, supplied);
    assert(!current ==> decision is Preserve);
    assert(decision matches LocalRenewal::SetDeadline(deadline) ==> supplied == Some(deadline));
}

pub fn check_observation_admission(owner: OwnerIdentity<'_>, count: usize, limit: usize) {
    let full = admits_transport_observation(Some(owner), owner, 2, 2);
    assert(!full); // checks observation_admission_result with check_observation_admission in ownership::observation_requires_exact_identity_and_room
    let room = admits_transport_observation(Some(owner), owner, 1, 2);
    assert(room);
    let other = OwnerIdentity { epoch: 8, ..owner };
    let captured = OwnerIdentity { epoch: 7, ..owner };
    let conflict = admits_transport_observation(Some(captured), other, 1, 2);
    assert(!conflict);
    let allowed = admits_transport_observation(None, owner, count, limit);
    assert(allowed ==> count < limit);
}

pub fn check_member_liveness(now_ms: i64, expires_at_ms: i64) {
    let at_expiry = member_is_live(12, 12);
    assert(!at_expiry); // checks member_liveness_result with check_member_liveness in ownership::member_claim_obeys_store_expiry_and_capacity
    let before_expiry = member_is_live(11, 12);
    assert(before_expiry);
    let live = member_is_live(now_ms, expires_at_ms);
    assert(live ==> now_ms < expires_at_ms);
}

pub fn check_member_claim(owned: u32, capacity: u32) {
    let full = member_can_claim(11, 12, false, 1, 1, 5, 5);
    assert(!full); // checks member_claim_result with check_member_claim in ownership::member_claim_obeys_store_expiry_and_capacity
    let available = member_can_claim(11, 12, false, 1, 1, 4, 5);
    assert(available);
    let draining = member_can_claim(11, 12, true, 1, 1, 4, 5);
    assert(!draining);
    let admitted = member_can_claim(11, 12, false, 1, 1, owned, capacity);
    assert(admitted ==> owned < capacity);
}

pub fn check_member_protocol(now_ms: i64, expires_at_ms: i64, protocol: u32, expected: u32) {
    let expired = member_blocks_protocol(12, 12, 2, 1);
    assert(!expired); // checks member_protocol_result with check_member_protocol in ownership::protocol_conflict_stops_at_store_expiry
    let incompatible = member_blocks_protocol(11, 12, 2, 1);
    assert(incompatible);
    let compatible = member_blocks_protocol(11, 12, 1, 1);
    assert(!compatible);
    let blocks = member_blocks_protocol(now_ms, expires_at_ms, protocol, expected);
    assert(blocks ==> protocol != expected && now_ms < expires_at_ms);
}

}
