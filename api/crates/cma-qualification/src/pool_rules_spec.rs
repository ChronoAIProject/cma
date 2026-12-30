verus! {
    pub open spec fn contains_rule(known: Seq<String>, candidate: &str) -> bool {
        exists|i: int| 0 <= i < known.len() && #[trigger] known[i]@ == candidate@
    }

    pub open spec fn offered_rule(armed: &str, known: Seq<String>, selectors: Seq<&str>) -> bool {
        exists|i: int| 0 <= i < selectors.len()
            && (#[trigger] selectors[i]@ == armed@ || contains_rule(known, selectors[i]))
    }

    pub open spec fn alias_rule(source: AliasSource, armed: &str, known: Seq<String>, candidate: &str) -> bool {
        known.len() < 16 && candidate@ != armed@ && !contains_rule(known, candidate)
            && (source == AliasSource::Operation || candidate@.len() > 0)
    }

    pub open spec fn cause_rule(cause: WarmPoolResumeCause) -> Seq<char> {
        if cause == WarmPoolResumeCause::ArmDropped {
            "arm_dropped"@
        } else if cause == WarmPoolResumeCause::Released {
            "released"@
        } else {
            "hold_expired"@
        }
    }

    pub open spec fn release_rule(remaining_ns: u128) -> WarmPoolResumeCause {
        if remaining_ns > 0 { WarmPoolResumeCause::Released } else { WarmPoolResumeCause::HoldExpired }
    }

    pub open spec fn release_time_rule(arrived_ms: u64, hold_ms: u64) -> u64 {
        if arrived_ms as int + hold_ms > u64::MAX { u64::MAX } else { (arrived_ms + hold_ms) as u64 }
    }

    pub open spec fn held_time_rule(arrived_ms: u64, resumed_ms: u64) -> u64 {
        if resumed_ms >= arrived_ms { (resumed_ms - arrived_ms) as u64 } else { 0 }
    }
}
