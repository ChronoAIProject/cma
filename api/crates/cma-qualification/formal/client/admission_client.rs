use cma_qualification::proof_rules::admission::*;
use vstd::prelude::*;

verus! {
    pub fn check_lifetime(ns: u128) {
        let result = valid_lifetime(ns);
        assert(result == (0 < ns <= 30_000_000_000)); // checks lifetime_rule with admission::check_lifetime in control_checkpoint_boundaries
        let last = valid_lifetime(30_000_000_000);
        assert(last);
        let empty = valid_lifetime(0);
        assert(!empty);
        let excess = valid_lifetime(30_000_000_001);
        assert(!excess);
    }

    pub fn check_digest(left: [u8; 32], right: [u8; 32]) {
        let result = same_digest(left, right);
        assert(result == (left@ =~= right@)); // checks digest_rule with admission::check_digest in transport::revoke_selector_boundaries
        let first: [u8; 32] = [1; 32];
        let other: [u8; 32] = [2; 32];
        assert(first@[0] == 1 && other@[0] == 2);
        let equal = same_digest(first, first);
        assert(equal);
        let different = same_digest(first, other);
        assert(!different);
    }

    pub fn check_control(agent: [u8; 32], owner: Option<[u8; 32]>, ns: u128) {
        let result = control_preflight(agent, owner, ns);
        assert(result == Err(ArmError::WrongAgent) <==> owner.is_some() && owner.unwrap()@ != agent@); // checks control_rule with admission::check_control in control_checkpoint_boundaries
        assert(result == Ok(()) <==> (owner.is_none() || owner.unwrap()@ == agent@) && 0 < ns <= 30_000_000_000);
        let first: [u8; 32] = [1; 32];
        let other: [u8; 32] = [2; 32];
        assert(first@[0] == 1 && other@[0] == 2);
        let wrong_owner = control_preflight(first, Some(other), 0);
        assert(wrong_owner == Err(ArmError::WrongAgent));
        let authorized = control_preflight(first, Some(first), 1);
        assert(authorized == Ok(()));
        let expired = control_preflight(first, None, 0);
        assert(expired == Err(ArmError::InvalidLifetime));
    }

    pub fn check_slot(duplicate: bool, count: usize) {
        let result = slot(duplicate, count);
        assert(result == Slot::Duplicate <==> duplicate);
        assert(result == Slot::Full <==> !duplicate && count >= 32); // checks slot_rule with admission::check_slot in control_checkpoint_boundaries
        let available = slot(false, 31);
        assert(available == Slot::Available);
        let full = slot(false, 32);
        assert(full == Slot::Full);
        let duplicate = slot(true, 32);
        assert(duplicate == Slot::Duplicate);
    }

    pub fn check_pool(reach: u128, hold: Option<u128>, bytes: usize) {
        let result = pool_preflight(reach, hold, bytes);
        assert(result == Err(WarmPoolArmError::InvalidLifetime) <==> reach == 0 || reach > 960_000_000_000 || (hold.is_some() && (hold.unwrap() == 0 || hold.unwrap() > 180_000_000_000))); // checks pool_rule with admission::check_pool in pool_checkpoint_boundaries
        assert(result.is_ok() ==> result.unwrap() as u128 == hold.unwrap_or(30_000_000_000));
        let longest = pool_preflight(960_000_000_000, Some(180_000_000_000), 1);
        assert(longest == Ok(180_000_000_000));
        let too_long = pool_preflight(960_000_000_001, None, 0);
        assert(too_long == Err(WarmPoolArmError::InvalidLifetime));
        let missing = pool_preflight(1, None, 0);
        assert(missing == Err(WarmPoolArmError::EmptySelector));
        let default_hold = pool_preflight(1, None, 1);
        assert(default_hold == Ok(30_000_000_000));
    }

    pub fn check_attempt(disarmed: bool, count: u8, remaining: u128) {
        let result = next_attempt(disarmed, count, remaining);
        assert(result.is_some() <==> !disarmed && remaining != 0 && count <= 11); // checks attempt_rule with admission::check_attempt in receiver_attempts_are_bounded_and_expiry_is_checked_on_use
        assert(result.is_some() ==> result.unwrap() as int == count + 1);
        let last = next_attempt(false, 11, 1);
        assert(last == Some(12));
        let exhausted = next_attempt(false, 12, 1);
        assert(exhausted.is_none());
        let expired = next_attempt(false, 0, 0);
        assert(expired.is_none());
        let disarmed_arm = next_attempt(true, 0, 1);
        assert(disarmed_arm.is_none());
    }
}
