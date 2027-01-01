verus! {
    pub open spec fn lifetime_rule(ns: u128) -> bool {
        1 <= ns <= 30 * 1_000_000_000
    }

    pub open spec fn digest_rule(left: [u8; 32], right: [u8; 32]) -> bool {
        left@ =~= right@
    }

    pub open spec fn control_rule(
        agent: [u8; 32], owner: Option<[u8; 32]>, ns: u128,
    ) -> Result<(), ArmError> {
        let authorized = owner.is_none() || owner.unwrap()@ == agent@;
        if !authorized {
            Err(ArmError::WrongAgent)
        } else if 1 <= ns <= 30_000_000_000 {
            Ok(())
        } else {
            Err(ArmError::InvalidLifetime)
        }
    }

    pub open spec fn slot_rule(duplicate: bool, count: usize) -> Slot {
        if !duplicate && count < 32 {
            Slot::Available
        } else if !duplicate {
            Slot::Full
        } else {
            Slot::Duplicate
        }
    }

    pub open spec fn pool_rule(
        reach_ns: u128, hold_ns: Option<u128>, selector_bytes: usize,
    ) -> Result<u64, WarmPoolArmError> {
        let duration = if hold_ns.is_some() { hold_ns.unwrap() } else { 30_000_000_000 };
        let in_bounds = 1 <= reach_ns <= 960 * 1_000_000_000
            && 1 <= duration <= 180 * 1_000_000_000;
        if in_bounds && selector_bytes > 0 {
            Ok(duration as u64)
        } else if in_bounds {
            Err(WarmPoolArmError::EmptySelector)
        } else {
            Err(WarmPoolArmError::InvalidLifetime)
        }
    }

    pub open spec fn attempt_rule(disarmed: bool, attempts: u8, remaining_ns: u128) -> Option<u8> {
        if !disarmed && remaining_ns > 0 && attempts < 12 {
            Some((attempts + 1) as u8)
        } else {
            None
        }
    }
}
