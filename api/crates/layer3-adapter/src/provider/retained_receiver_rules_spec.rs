verus! {

pub open spec fn pod_cohort_member_rule(
    namespace: Option<&str>, expected_namespace: &str, uid: Option<&str>,
    captured_uid: Option<&str>, member_uid: &str, owners: &[&str], result: PodCohortMember,
) -> bool {
    match (namespace, uid) {
        (Some(namespace), Some(uid)) if namespace@ == expected_namespace@ && uid@.len() > 0 => {
            let captured = match captured_uid { Some(captured) => captured@ == uid@, None => false };
            let belongs = captured || exists|i: int| 0 <= i < owners@.len() && owners@[i]@ == member_uid@;
            if belongs { result is Include } else { result is Ignore }
        },
        _ => result is Invalid,
    }
}

pub open spec fn owned_pod_cohort_rule(owned: &[&str], successor: Option<&str>, result: bool) -> bool {
    match successor {
        None => result <==> owned@.len() == 0,
        Some(uid) => result <==> owned@.len() == 1 && owned@[0]@ == uid@,
    }
}

pub open spec fn retained_runtime_boot_rule(
    expected_handle: &str, expected_boot: &str, observed_handle: &str, observed_boot: &str,
    running: bool, accepted: bool,
) -> bool {
    accepted <==> running && expected_boot@.len() > 0
        && (expected_handle@, expected_boot@) == (observed_handle@, observed_boot@)
}

pub open spec fn retained_pod_capture_rule(
    version: Option<&str>, reread_version: Option<&str>, member_uid: &str, pod_uid: &str,
    same_binding: bool, accepted: bool,
) -> bool {
    accepted <==> match (version, reread_version) {
        (Some(before), Some(after)) => same_binding && before@ == after@
            && before@.len() > 0 && member_uid@.len() > 0 && pod_uid@.len() > 0,
        _ => false,
    }
}

pub open spec fn suspended_predecessor_member_rule(
    expected_uid: &str, expected_home: &str, expected_revision: &str,
    observed_uid: Option<&str>, observed_home: &str, observed_revision: Option<&str>,
    mode: Option<&str>, accepted: bool,
) -> bool {
    accepted <==> match (observed_uid, observed_revision, mode) {
        (Some(uid), Some(revision), Some(mode)) =>
            (uid@, observed_home@, revision@, mode@)
                == (expected_uid@, expected_home@, expected_revision@, "Suspended"@)
            && uid@.len() > 0 && revision@.len() > 0,
        _ => false,
    }
}

pub open spec fn replacement_observation_rule(
    old_generation: u64, new_generation: u64,
    member_version: &str, reread_version: &str, pod_uid: &str, reread_pod_uid: &str,
    result: bool,
) -> bool {
    (old_generation < new_generation && old_generation != 0
        && member_version@.len() != 0 && pod_uid@.len() != 0
        && (member_version@, pod_uid@) == (reread_version@, reread_pod_uid@)) == result
}

}
