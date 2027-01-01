verus! {

pub open spec fn funding_window_rule(now: u64, until: u64, result: bool) -> bool {
    result <==> now < until && (until as int) <= (now as int) + 330
}

pub open spec fn funding_retains_home_rule(policy: Option<&str>, result: bool) -> bool {
    result <==> policy.is_some() && policy.unwrap()@ == "Retain"@
}

pub open spec fn funding_policy_admission_rule(policy: Option<&str>, null: bool, result: bool) -> bool {
    result <==> null || policy.is_some() && policy.unwrap()@ == "Retain"@
}

pub open spec fn funding_renewal_rule(
    previous: i64, now: i64, requested: i64, result: FundingRenewal,
) -> bool {
    &&& (result is Expired <==> previous <= now)
    &&& (result is AlreadyCovered <==> previous > now && previous >= requested)
    &&& (result is Extend <==> previous > now && previous < requested)
}

pub open spec fn funding_confirmation_rule(
    expected_uid: Option<&str>, observed_uid: Option<&str>, requested: &str,
    observed: Option<&str>, policy: Option<&str>, result: bool,
) -> bool {
    result <==> {
        &&& match (expected_uid, observed_uid) {
            (None, None) => true,
            (Some(expected), Some(observed)) => expected@ == observed@,
            _ => false,
        }
        &&& observed.is_some() && observed.unwrap()@ == requested@
        &&& policy.is_some() && policy.unwrap()@ == "Retain"@
    }
}

}
