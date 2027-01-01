verus! {

pub open spec fn native_status_requires_assignment_rule(
    prepared: bool, native_home: bool, result: bool,
) -> bool {
    result <==> prepared || native_home
}

pub open spec fn native_status_admission_rule(
    belongs: bool, needs_status_reads: bool, result: NativeStatusAdmission,
) -> bool {
    &&& (result is InvalidPlan <==> !belongs)
    &&& (result is RequiresAdmittedReads <==> belongs && needs_status_reads)
    &&& (result is Exchange <==> belongs && !needs_status_reads)
}

pub open spec fn native_runtime_identities_rule(
    retained_request: &str, observed_request: &str, retained_home: &str,
    observed_home: Option<&str>, result: Option<bool>,
) -> bool {
    result == if retained_request@ != observed_request@ { Some(false) } else {
        match observed_home {
            Some(home) => Some(retained_home@ == home@),
            None => None,
        }
    }
}

pub open spec fn native_status_scope_rule(
    requested: (&str, u64, &str), retained: (&str, u64, Option<&str>), result: bool,
) -> bool {
    result <==> requested.0@ == retained.0@ && requested.1 == retained.1
        && match retained.2 {
            Some(home) => home@ == requested.2@,
            None => false,
        }
}

pub open spec fn native_status_reply_rule(
    pod_matches: bool, assignment_matches: Option<bool>, result: bool,
) -> bool {
    result <==> pod_matches && assignment_matches == Some(true)
}

pub open spec fn native_runtime_home_scope_rule(native_vct: bool, observed: Option<&str>, expected: &str, result: bool) -> bool {
    result <==> native_vct && observed.is_some() && observed.unwrap()@ == expected@
}

pub open spec fn native_runtime_origin_matches_rule(recorded_name: Option<&str>, recorded_uid: &str, runtime_name: &str, runtime_uid: &str, result: bool) -> bool {
    result <==> recorded_name.is_some()
        && recorded_name.unwrap()@ == runtime_name@
        && recorded_uid@ == runtime_uid@
}

pub open spec fn native_runtime_template_rule<E>(retained_upgrade: bool, template: Result<(), E>, result: Result<(), E>) -> bool {
    (retained_upgrade ==> result == Ok(())) && (!retained_upgrade ==> result == template)
}

pub open spec fn native_runtime_proof_identity_rule(retained: &str, observed: &str, result: bool) -> bool {
    result <==> retained@ == observed@
}

}
