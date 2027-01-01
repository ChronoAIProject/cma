verus! {

pub open spec fn reclaimer_label_equals(value: Option<&str>, expected: &str) -> bool {
    value is Some && value->Some_0@ == expected@
}

pub open spec fn reclaimer_capture_scope_rule(
    target: (&str, &str), expected_creator: Option<&str>, observed_name: Option<&str>,
    observed_namespace: Option<&str>, labels: Option<ReclaimerLabels>,
    result: ReclaimerCaptureScope,
) -> bool {
    let scope = reclaimer_label_equals(observed_name, target.0)
        && reclaimer_label_equals(observed_namespace, target.1);
    let provider = labels is Some && reclaimer_label_equals(labels->Some_0.sandbox, target.0);
    let creator = expected_creator is None || (labels is Some
        && reclaimer_label_equals(labels->Some_0.creator, expected_creator->Some_0));
    &&& (result is ScopeChanged) <==> !scope
    &&& (result is MissingLabels) <==> (scope && labels is None)
    &&& (result is ProviderIdChanged) <==> (scope && labels is Some && !provider)
    &&& (result is CreatorChanged) <==> (scope && provider && !creator)
    &&& (result is Qualified) <==> (scope && provider && creator)
}

}
