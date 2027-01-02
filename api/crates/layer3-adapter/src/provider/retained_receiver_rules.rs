//! Complete owned-Pod evidence for a retained Runtime's predecessor.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_receiver_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PodCohortMember {
    Include,
    Ignore,
    Invalid,
}

/// Provider identity projected from one Pod in a complete inventory.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedPodObservation<'a> {
    pub namespace: Option<&'a str>,
    pub uid: Option<&'a str>,
    pub owners: &'a [&'a str],
}

/// Rule — Keep every matching Pod in inventory order and refuse the inventory if any row is invalid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_pod_inventory_rule(pods, namespace, captured_uid, member_uid, result)))]
pub fn retained_pod_inventory<'a>(
    pods: &[RetainedPodObservation<'a>],
    namespace: &str,
    captured_uid: Option<&str>,
    member_uid: &str,
) -> Option<Vec<&'a str>> {
    let mut owned = Vec::new();
    let mut invalid = false;
    let mut index = 0;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(owned@ =~= Seq::<&str>::empty());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= pods@.len(),
        (if invalid { None } else { Some(owned@) })
            == inventory_prefix(pods@, index as nat, namespace, captured_uid, member_uid),
        decreases pods.len() - index,
    ))]
    while index < pods.len() {
        let pod = pods[index];
        let membership = pod_cohort_member(
            pod.namespace,
            namespace,
            pod.uid,
            captured_uid,
            member_uid,
            pod.owners,
        );
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost previous = if invalid { None } else { Some(owned@) };
        }
        match (membership, pod.uid) {
            (PodCohortMember::Include, Some(uid)) => owned.push(uid),
            (PodCohortMember::Invalid, _) => invalid = true,
            _ => {}
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(pods@[index as int] == pod);
            let selected = cohort_membership(
                pod.namespace, namespace, pod.uid, captured_uid, member_uid, pod.owners,
            );
            assert(pod_cohort_member_rule(
                pod.namespace, namespace, pod.uid, captured_uid, member_uid, pod.owners, selected,
            ));
            assert(selected == membership);
            assert((if invalid { None } else { Some(owned@) })
                == inventory_step(previous, pod.uid, membership));
            reveal_with_fuel(inventory_prefix, 2);
            assert(inventory_prefix(pods@, index as nat + 1, namespace, captured_uid, member_uid)
                == inventory_step(previous, pod.uid, membership));
        }
        index += 1;
    }
    if invalid {
        None
    } else {
        Some(owned)
    }
}

/// Rule — A complete Pod inventory includes the exact captured UID or any Pod naming the member as an owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pod_cohort_member_rule(namespace, expected_namespace, uid, captured_uid, member_uid, owners, result)))]
pub fn pod_cohort_member(
    namespace: Option<&str>,
    expected_namespace: &str,
    uid: Option<&str>,
    captured_uid: Option<&str>,
    member_uid: &str,
    owners: &[&str],
) -> PodCohortMember {
    let Some(observed_namespace) = namespace else {
        return PodCohortMember::Invalid;
    };
    let Some(observed_uid) = uid else {
        return PodCohortMember::Invalid;
    };
    if observed_namespace != expected_namespace || observed_uid.is_empty() {
        return PodCohortMember::Invalid;
    }
    if let Some(captured_uid) = captured_uid {
        if observed_uid == captured_uid {
            return PodCohortMember::Include;
        }
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners.len(),
            namespace == Some(observed_namespace), uid == Some(observed_uid),
            observed_namespace@ == expected_namespace@, observed_uid@.len() > 0,
            forall|i: int| 0 <= i < index ==> #[trigger] owners@[i]@ != member_uid@,
        decreases owners.len() - index,
    ))]
    while index < owners.len() {
        if owners[index] == member_uid {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(0 <= index < owners@.len() && owners@[index as int]@ == member_uid@);
                assert(exists|i: int| 0 <= i < owners@.len() && #[trigger] owners@[i]@ == member_uid@);
            }
            return PodCohortMember::Include;
        }
        index += 1;
    }
    PodCohortMember::Ignore
}

/// Rule — An absent member has no owned Pod. A replacement has exactly the named successor Pod.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_pod_cohort_rule(owned, successor, result)))]
pub fn exact_owned_pod(owned: &[&str], successor: Option<&str>) -> bool {
    match successor {
        None => owned.is_empty(),
        Some(uid) => owned.len() == 1 && owned[0] == uid,
    }
}

/// Rule — Runtime status must name the expected handle and nonempty boot and report a running Runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_runtime_boot_rule(expected_handle, expected_boot, observed_handle, observed_boot, running, result)))]
pub fn retained_runtime_boot(
    expected_handle: &str,
    expected_boot: &str,
    observed_handle: &str,
    observed_boot: &str,
    running: bool,
) -> bool {
    running
        && !expected_boot.is_empty()
        && observed_handle == expected_handle
        && observed_boot == expected_boot
}

/// Expected and observed Runtime values from the authenticated status exchange.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedRuntimeStatus<'a> {
    pub expected_handle: &'a str,
    pub expected_boot: &'a str,
    pub observed_handle: &'a str,
    pub observed_boot: &'a str,
    pub running: bool,
}

/// Rule — Capture the Pod only after the Runtime confirms the boot and the same binding and member revision still hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_pod_capture_rule(version, reread_version, before, after, status, result)))]
pub fn retained_pod_capture(
    version: Option<&str>,
    reread_version: Option<&str>,
    before: RetainedPodBinding<'_>,
    after: RetainedPodBinding<'_>,
    status: RetainedRuntimeStatus<'_>,
) -> bool {
    let Some(version) = version else {
        return false;
    };
    !version.is_empty()
        && reread_version == Some(version)
        && !before.sandbox_uid.is_empty()
        && !before.pod_uid.is_empty()
        && retained_runtime_boot(
            status.expected_handle,
            status.expected_boot,
            status.observed_handle,
            status.observed_boot,
            status.running,
        )
        && before.sandbox_name == after.sandbox_name
        && before.sandbox_uid == after.sandbox_uid
        && before.pod_name == after.pod_name
        && before.pod_uid == after.pod_uid
        && before.ipv6 == after.ipv6
        && before.ip_bits == after.ip_bits
        && before.runtime_generation == after.runtime_generation
        && match (before.runtime_container_id, after.runtime_container_id) {
            (Some(left), Some(right)) => left == right,
            (None, None) => true,
            _ => false,
        }
        && before.runtime_restart_count == after.runtime_restart_count
}

/// Rule — Absence must be observed on the exact suspended member, Home and provider revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suspended_predecessor_member_rule(expected_uid, expected_home, expected_revision, observed_uid, observed_home, observed_revision, mode, result)))]
pub fn suspended_predecessor_member(
    expected_uid: &str,
    expected_home: &str,
    expected_revision: &str,
    observed_uid: Option<&str>,
    observed_home: &str,
    observed_revision: Option<&str>,
    mode: Option<&str>,
) -> bool {
    let (Some(uid), Some(revision), Some(mode)) = (observed_uid, observed_revision, mode) else {
        return false;
    };
    !expected_uid.is_empty()
        && !expected_revision.is_empty()
        && uid == expected_uid
        && observed_home == expected_home
        && revision == expected_revision
        && mode == "Suspended"
}

/// Identifies the retained Runtime on either side of a provider observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedRuntimeIdentity<'a> {
    pub sandbox: &'a str,
    pub runtime: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
}

/// Rule — An observed successor needs a later generation and different boot on the original Runtime and Home.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures retained_successor_rule(predecessor, successor, captured_pod, accepted)))]
pub fn retained_successor(
    predecessor: RetainedRuntimeIdentity<'_>,
    successor: RetainedRuntimeIdentity<'_>,
    captured_pod: &str,
) -> bool {
    predecessor.sandbox == successor.sandbox
        && predecessor.runtime == successor.runtime
        && predecessor.home == successor.home
        && predecessor.generation > 0
        && successor.generation > predecessor.generation
        && !predecessor.boot.is_empty()
        && !successor.boot.is_empty()
        && predecessor.boot != successor.boot
        && !captured_pod.is_empty()
}

/// Rule — Inspect replacement inventory only for a different Pod belonging to the captured member.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures replacement_member_rule(captured_member, captured_pod, observed_member, observed_pod, accepted)))]
pub fn replacement_member(
    captured_member: &str,
    captured_pod: &str,
    observed_member: &str,
    observed_pod: &str,
) -> bool {
    captured_member == observed_member && captured_pod != observed_pod
}

/// The full Pod binding sampled on each side of the Runtime status exchange.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedPodBinding<'a> {
    pub sandbox_name: &'a str,
    pub sandbox_uid: &'a str,
    pub pod_name: &'a str,
    pub pod_uid: &'a str,
    pub ipv6: bool,
    pub ip_bits: u128,
    pub runtime_generation: Option<u64>,
    pub runtime_container_id: Option<&'a str>,
    pub runtime_restart_count: Option<i32>,
}

/// Rule — A replacement must be newer and retain the same provider revision and full Pod binding around the observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replacement_observation_rule(old_generation, new_generation, member_version, reread_version, before, after, result)))]
pub fn replacement_observation(
    old_generation: u64,
    new_generation: u64,
    member_version: &str,
    reread_version: &str,
    before: RetainedPodBinding<'_>,
    after: RetainedPodBinding<'_>,
) -> bool {
    old_generation > 0
        && new_generation > old_generation
        && !member_version.is_empty()
        && member_version == reread_version
        && !before.pod_uid.is_empty()
        && before.sandbox_name == after.sandbox_name
        && before.sandbox_uid == after.sandbox_uid
        && before.pod_name == after.pod_name
        && before.pod_uid == after.pod_uid
        && before.ipv6 == after.ipv6
        && before.ip_bits == after.ip_bits
        && before.runtime_generation == after.runtime_generation
        && match (before.runtime_container_id, after.runtime_container_id) {
            (Some(before), Some(after)) => before == after,
            (None, None) => true,
            _ => false,
        }
        && before.runtime_restart_count == after.runtime_restart_count
}
