verus! {

pub open spec fn native_claim_plan_rule<Observed, Post>(
    observed: Option<Observed>, post: Option<Post>, result: NativeClaimPlan<Observed, Post>,
) -> bool {
    match (observed, post, result) {
        (Some(wanted), Some(original), NativeClaimPlan::Observe(actual, post)) =>
            wanted == actual && original == post,
        (Some(wanted), None, NativeClaimPlan::Reuse(actual)) => wanted == actual,
        (None, original, NativeClaimPlan::Create(post)) => original == post,
        _ => false,
    }
}

pub open spec fn native_claim_matches_receipt_rule(
    recorded_name: &str, desired_name: &str, uid_valid: bool, result: bool,
) -> bool {
    result <==> recorded_name@ == desired_name@ && uid_valid
}

pub open spec fn native_claim_assignment_rule(
    recorded: Option<&str>, observed: Option<&str>, result: bool,
) -> bool {
    result <==> match (recorded, observed) {
        (None, _) => true,
        (Some(expected), Some(actual)) => actual@ == expected@,
        (Some(_), None) => false,
    }
}

pub open spec fn native_claim_no_overrides_rule(
    env: NativeClaimOverrideShape, volume_templates: NativeClaimOverrideShape,
    lifecycle: NativeClaimOverrideShape, pod_metadata: NativeClaimOverrideShape, result: bool,
) -> bool {
    result <==> (env is Missing || env == NativeClaimOverrideShape::Array(0))
        && (volume_templates is Missing || volume_templates == NativeClaimOverrideShape::Array(0))
        && (lifecycle is Missing || lifecycle == NativeClaimOverrideShape::Object(0))
        && (pod_metadata is Missing || pod_metadata == NativeClaimOverrideShape::Object(0))
}

pub open spec fn native_claim_journal_rule<J, S>(
    journal: Option<J>, key: Option<&str>, scope: Option<S>, result: NativeClaimJournal<J, S>,
) -> bool {
    match result {
        NativeClaimJournal::Ordinary => journal is None,
        NativeClaimJournal::MissingKey => journal is Some && key is None,
        NativeClaimJournal::MissingScope => journal is Some && key is Some && scope is None,
        NativeClaimJournal::Journaled(retained, provider) =>
            journal == Some(retained) && key is Some && scope == Some(provider),
    }
}

pub open spec fn native_claim_delete_absence_rule(code: u16, result: bool) -> bool {
    result <==> code == 404
}

}
