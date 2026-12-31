verus! {

pub open spec fn direct_pod_disposition_rule(
    namespace: Option<&str>,
    expected_namespace: &str,
    uid: Option<&str>,
    captured_uid: Option<&str>,
    owner_uids: Seq<&str>,
    member_uid: &str,
    result: DirectPodDisposition,
) -> bool {
    let in_scope = namespace.is_some() && namespace->Some_0@ == expected_namespace@;
    let captured = captured_uid.is_some() && uid.is_some() && captured_uid->Some_0@ == uid->Some_0@;
    let member_owned = exists |i: int| 0 <= i < owner_uids.len()
        && (#[trigger] owner_uids[i])@ == member_uid@;
    match result {
        DirectPodDisposition::OutsideNamespace => !in_scope,
        DirectPodDisposition::Captured => in_scope && captured,
        DirectPodDisposition::MemberOwned => in_scope && !captured && member_owned,
        DirectPodDisposition::Unrelated => in_scope && !captured && !member_owned,
    }
}

pub open spec fn direct_pod_absence_version_rule(observed: Option<&str>, result: &str) -> bool {
    let usable = observed.is_some()
        && observed->Some_0@.len() > 0 && observed->Some_0@ != "0"@;
    if usable {
        observed == Some(result)
    } else {
        result == DIRECT_POD_ABSENCE_FALLBACK
    }
}

}
