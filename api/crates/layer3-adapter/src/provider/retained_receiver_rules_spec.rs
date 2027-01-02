verus! {

pub open spec fn inventory_result<'a>(result: Option<Vec<&'a str>>) -> Option<Seq<&'a str>> {
    match result {
        Some(owned) => Some(owned@),
        None => None,
    }
}

pub open spec fn inventory_step<'a>(
    owned: Option<Seq<&'a str>>, uid: Option<&'a str>, membership: PodCohortMember,
) -> Option<Seq<&'a str>> {
    match (owned, uid, membership) {
        (Some(owned), Some(uid), PodCohortMember::Include) => Some(owned.push(uid)),
        (_, _, PodCohortMember::Invalid) => None,
        _ => owned,
    }
}

pub open spec fn cohort_membership(
    namespace: Option<&str>, expected_namespace: &str, uid: Option<&str>,
    captured_uid: Option<&str>, member_uid: &str, owners: &[&str],
) -> PodCohortMember {
    match (namespace, uid) {
        (Some(namespace), Some(uid)) if namespace@ == expected_namespace@ && uid@.len() > 0 => {
            let captured = match captured_uid { Some(captured) => captured@ == uid@, None => false };
            let belongs = captured || exists|i: int| 0 <= i < owners@.len() && owners@[i]@ == member_uid@;
            if belongs { PodCohortMember::Include } else { PodCohortMember::Ignore }
        },
        _ => PodCohortMember::Invalid,
    }
}

pub open spec fn inventory_prefix<'a>(
    pods: Seq<RetainedPodObservation<'a>>, end: nat, namespace: &str,
    captured_uid: Option<&str>, member_uid: &str,
) -> Option<Seq<&'a str>>
    decreases end,
{
    if end == 0 {
        Some(Seq::empty())
    } else {
        let pod = pods[end - 1];
        inventory_step(
            inventory_prefix(pods, (end - 1) as nat, namespace, captured_uid, member_uid),
            pod.uid,
            cohort_membership(pod.namespace, namespace, pod.uid, captured_uid, member_uid, pod.owners),
        )
    }
}

pub open spec fn retained_pod_inventory_rule<'a>(
    pods: &[RetainedPodObservation<'a>], namespace: &str, captured_uid: Option<&str>,
    member_uid: &str, result: Option<Vec<&'a str>>,
) -> bool {
    inventory_result(result) == inventory_prefix(pods@, pods@.len(), namespace, captured_uid, member_uid)
}

pub open spec fn pod_cohort_member_rule(
    namespace: Option<&str>, expected_namespace: &str, uid: Option<&str>,
    captured_uid: Option<&str>, member_uid: &str, owners: &[&str], result: PodCohortMember,
) -> bool {
    result == cohort_membership(namespace, expected_namespace, uid, captured_uid, member_uid, owners)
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
    version: Option<&str>, reread_version: Option<&str>,
    before: RetainedPodBinding<'_>, after: RetainedPodBinding<'_>,
    status: RetainedRuntimeStatus<'_>, accepted: bool,
) -> bool {
    accepted <==> {
        &&& version matches Some(revision) && revision@.len() > 0
            && reread_version matches Some(current) && revision@ == current@
        &&& before.sandbox_uid@.len() > 0 && before.pod_uid@.len() > 0
        &&& status.running && status.expected_boot@.len() > 0
        &&& (status.expected_handle@, status.expected_boot@)
            == (status.observed_handle@, status.observed_boot@)
        &&& (before.sandbox_name@, before.sandbox_uid@, before.pod_name@, before.pod_uid@)
            == (after.sandbox_name@, after.sandbox_uid@, after.pod_name@, after.pod_uid@)
        &&& before.ipv6 == after.ipv6
        &&& before.ip_bits == after.ip_bits
        &&& (before.runtime_generation, before.runtime_restart_count)
            == (after.runtime_generation, after.runtime_restart_count)
        &&& optional_container_id(before.runtime_container_id) == optional_container_id(after.runtime_container_id)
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

pub open spec fn retained_successor_rule(
    predecessor: RetainedRuntimeIdentity<'_>, successor: RetainedRuntimeIdentity<'_>,
    captured_pod: &str, accepted: bool,
) -> bool {
    accepted <==> {
        &&& (predecessor.sandbox@, predecessor.runtime@, predecessor.home@)
            == (successor.sandbox@, successor.runtime@, successor.home@)
        &&& 0 < predecessor.generation < successor.generation
        &&& predecessor.boot@.len() > 0 && successor.boot@.len() > 0
        &&& predecessor.boot@ != successor.boot@
        &&& captured_pod@.len() > 0
    }
}

pub open spec fn replacement_member_rule(
    captured_member: &str, captured_pod: &str, observed_member: &str, observed_pod: &str, accepted: bool,
) -> bool {
    accepted <==> captured_member@ == observed_member@ && captured_pod@ != observed_pod@
}

pub open spec fn optional_container_id(id: Option<&str>) -> Option<Seq<char>> {
    match id {
        Some(id) => Some(id@),
        None => None,
    }
}

pub open spec fn replacement_observation_rule(
    old_generation: u64, new_generation: u64,
    member_version: &str, reread_version: &str,
    before: RetainedPodBinding<'_>, after: RetainedPodBinding<'_>, result: bool,
) -> bool {
    result <==> {
        &&& 0 < old_generation < new_generation
        &&& member_version@.len() != 0 && member_version@ == reread_version@
        &&& before.pod_uid@.len() != 0
        &&& (before.sandbox_name@, before.sandbox_uid@, before.pod_name@, before.pod_uid@)
            == (after.sandbox_name@, after.sandbox_uid@, after.pod_name@, after.pod_uid@)
        &&& (before.ipv6, before.ip_bits) == (after.ipv6, after.ip_bits)
        &&& (before.runtime_generation, before.runtime_restart_count)
            == (after.runtime_generation, after.runtime_restart_count)
        &&& optional_container_id(before.runtime_container_id) == optional_container_id(after.runtime_container_id)
    }
}

}
