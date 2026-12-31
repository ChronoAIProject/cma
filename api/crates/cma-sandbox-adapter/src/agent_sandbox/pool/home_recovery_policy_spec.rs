verus! {

pub open spec fn home_recovery_claim_rule(recorded_name: &str, desired_name: &str, uid_valid: bool, result: bool) -> bool {
    result <==> recorded_name@ == desired_name@ && uid_valid
}

pub open spec fn home_recovery_origin_rule(
    request_matches: bool, original_claim: &str, observed_claim: &str,
    original_uid: &str, observed_uid: &str, original_member: Option<&str>,
    observed_member: Option<&str>, result: bool,
) -> bool {
    result <==> {
        &&& request_matches
        &&& original_claim@ == observed_claim@
        &&& original_uid@ == observed_uid@
        &&& (original_member.is_none() ||
            observed_member.is_some() && original_member.unwrap()@ == observed_member.unwrap()@)
    }
}

}
