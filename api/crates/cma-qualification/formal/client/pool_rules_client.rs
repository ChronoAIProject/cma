use cma_qualification::proof_rules::pool_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_contains(known: &[String], candidate: &str) {
        let result = contains_alias(known, candidate);
        assert(result <==> exists|i: int| 0 <= i < known.len() && #[trigger] known@[i]@ == candidate@); // checks contains_rule with pool_rules::check_contains in pool_alias_limit_and_release
        let empty = contains_alias(&[], "a");
        assert(!empty);
        let one = [String::from_str("a")];
        let present = contains_alias(&one, "a");
        assert(present);
    }

    pub fn check_offered(armed: &str, known: &[String], selectors: &[&str]) {
        proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit(""); }
        let result = offered(armed, known, selectors);
        assert(result ==> selectors.len() > 0); // checks offered_rule with pool_rules::check_offered in pool_alias_limit_and_release
        let direct_selector: [&str; 1] = ["a"];
        let other_selector: [&str; 1] = ["b"];
        let direct = offered("a", &[], &direct_selector);
        let missing = offered("a", &[], &other_selector);
        assert(direct_selector@[0]@ == "a"@ && other_selector@[0]@ == "b"@);
        assert(direct);
        assert(!missing);
    }

    pub fn check_alias(source: AliasSource, armed: &str, known: &[String], candidate: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit(""); }
        let result = add_alias(source, armed, known, candidate);
        assert(result ==> known.len() < 16 && candidate@ != armed@); // checks alias_rule with pool_rules::check_alias in pool_alias_limit_and_release
        let fresh = add_alias(AliasSource::Member, "a", &[], "b");
        let same = add_alias(AliasSource::Member, "a", &[], "a");
        let remote_empty = add_alias(AliasSource::Member, "a", &[], "");
        let local_empty = add_alias(AliasSource::Operation, "a", &[], "");
        assert(fresh && !same && !remote_empty && local_empty);
    }

    pub fn check_cause(cause: WarmPoolResumeCause) {
        let result = cause.as_str();
        assert(result@ == "released"@ <==> cause == WarmPoolResumeCause::Released); // checks cause_rule with pool_rules::check_cause in pool_alias_limit_and_release
        let released = WarmPoolResumeCause::Released.as_str();
        let expired = WarmPoolResumeCause::HoldExpired.as_str();
        assert(released@ == "released"@ && expired@ == "hold_expired"@);
    }

    pub fn check_release(remaining: u128) {
        let result = release_cause(remaining);
        assert(result == WarmPoolResumeCause::Released <==> remaining > 0); // checks release_rule with pool_rules::check_release in pool_alias_limit_and_release
        let early = release_cause(1);
        let deadline = release_cause(0);
        assert(early == WarmPoolResumeCause::Released && deadline == WarmPoolResumeCause::HoldExpired);
    }

    pub fn check_release_time(arrival: u64, hold: u64) {
        let result = release_time(arrival, hold);
        assert(result as int == if arrival as int + hold <= u64::MAX { arrival as int + hold } else { u64::MAX as int }); // checks release_time_rule with pool_rules::check_release_time in pool_alias_limit_and_release
        let value = release_time(10, 20);
        let overflow = release_time(u64::MAX, 1);
        assert(value == 30 && overflow == u64::MAX);
    }

    pub fn check_held_time(arrival: u64, resumed: u64) {
        let result = held_time(arrival, resumed);
        assert(result as int == if resumed >= arrival { resumed as int - arrival } else { 0 }); // checks held_time_rule with pool_rules::check_held_time in pool_alias_limit_and_release
        let measured = held_time(10, 30);
        let reversed = held_time(30, 10);
        assert(measured == 20 && reversed == 0);
    }
}
