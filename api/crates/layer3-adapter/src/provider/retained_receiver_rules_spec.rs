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
