verus! {

pub open spec fn owned_pod_cohort_rule(owned: &[&str], successor: Option<&str>, result: bool) -> bool {
    match successor {
        None => result <==> owned@ == Seq::<&str>::empty(),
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
