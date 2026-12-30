#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("direct_pod_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DIRECT_POD_ABSENCE_FALLBACK: &str = "absent-get";

// Kubernetes gives resourceVersion=0 special Any read semantics: https://kubernetes.io/docs/reference/using-api/api-concepts/#resource-versions
#[cfg_attr(verus_keep_ghost, verus_verify)]
const ANY_RESOURCE_VERSION: &str = "0";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DirectPodDisposition {
    OutsideNamespace,
    Captured,
    MemberOwned,
    Unrelated,
}

// Rule — Check the namespace first, then the captured UID, then a matching member owner UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_pod_disposition_rule(namespace, expected_namespace, uid, captured_uid, owner_uids@, member_uid, result)))]
pub fn direct_pod_disposition(
    namespace: Option<&str>,
    expected_namespace: &str,
    uid: Option<&str>,
    captured_uid: Option<&str>,
    owner_uids: &[&str],
    member_uid: &str,
) -> DirectPodDisposition {
    if namespace != Some(expected_namespace) {
        return DirectPodDisposition::OutsideNamespace;
    }
    if captured_uid.is_some() && uid == captured_uid {
        return DirectPodDisposition::Captured;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owner_uids.len(),
            namespace.is_some() && namespace->Some_0@ == expected_namespace@,
            !(captured_uid.is_some() && uid.is_some() && captured_uid->Some_0@ == uid->Some_0@),
            forall |i: int| 0 <= i < index ==> (#[trigger] owner_uids@[i])@ != member_uid@,
        decreases owner_uids.len() - index,
    ))]
    while index < owner_uids.len() {
        if owner_uids[index] == member_uid {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < owner_uids@.len()
                    && (#[trigger] owner_uids@[i])@ == member_uid@) by {
                    assert(0 <= (index as int) < owner_uids@.len());
                    assert(owner_uids@[index as int]@ == member_uid@);
                };
            }
            return DirectPodDisposition::MemberOwned;
        }
        index += 1;
    }
    DirectPodDisposition::Unrelated
}

// Rule — Preserve the observed version when present, nonempty, and different from the special zero marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures direct_pod_absence_version_rule(observed, result)))]
pub fn direct_pod_absence_version(observed: Option<&str>) -> &str {
    match observed {
        Some(version) if !version.is_empty() && version != ANY_RESOURCE_VERSION => version,
        _ => DIRECT_POD_ABSENCE_FALLBACK,
    }
}
