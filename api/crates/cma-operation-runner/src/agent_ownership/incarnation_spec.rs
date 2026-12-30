use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn allowed_token_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
}

pub open spec fn token_byte_result(byte: u8, result: bool) -> bool {
    result == allowed_token_byte(byte)
}

pub open spec fn token_prefix(bytes: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> allowed_token_byte(#[trigger] bytes[i])
}

pub open spec fn safe_token_result(value: &str, result: bool) -> bool {
    let bytes = value.spec_bytes();
    result == (1 <= bytes.len() <= 128 && token_prefix(bytes, bytes.len() as int))
}

pub open spec fn incarnation_prefix(bytes: Seq<u8>, end: int, divider: Option<usize>) -> bool {
    match divider {
        None => token_prefix(bytes, end),
        Some(at) => 0 <= at < end
            && bytes[at as int] == 47
            && forall|i: int| 0 <= i < end && i != at ==> allowed_token_byte(#[trigger] bytes[i]),
    }
}

pub open spec fn safe_incarnation_result(bytes: Seq<u8>, result: bool) -> bool {
    result == (exists|at: usize| #[trigger] incarnation_prefix(bytes, bytes.len() as int, Some(at))
        && 1 <= at <= 128
        && 1 <= bytes.len() as int - at - 1 <= 128)
}

pub open spec fn incarnation_claim_result(
    pid: u32, pod_uid: &str, instance_id: &str, result: bool,
) -> bool {
    result == (pid == 1 && safe_token_result(pod_uid, true)
        && 1 <= instance_id.spec_bytes().len() <= 128)
}

pub open spec fn prior_incarnation_result(
    current: IncarnationIdentity<'_>, prior: IncarnationIdentity<'_>, result: bool,
) -> bool {
    result == (prior.pod_uid@ == current.pod_uid@
        && safe_incarnation_result(prior.container_incarnation.spec_bytes(), true)
        && prior.container_incarnation@ != current.container_incarnation@
        && prior.instance_id.spec_bytes().len() > 0
        && prior.instance_id@ != current.instance_id@)
}

pub open spec fn mount_window(root: Seq<u8>, needle: Seq<u8>, start: int) -> bool {
    0 < needle.len() && 0 <= start && start + needle.len() <= root.len()
        && forall|i: int| 0 <= i < needle.len() ==> root[start + i] == #[trigger] needle[i]
}

pub open spec fn first_mount_window(root: Seq<u8>, needle: Seq<u8>, start: int) -> bool {
    mount_window(root, needle, start)
        && forall|i: int| 0 <= i < start ==> !mount_window(root, needle, i)
}

proof fn first_mount_window_unique(root: Seq<u8>, needle: Seq<u8>, left: int, right: int)
    requires first_mount_window(root, needle, left), first_mount_window(root, needle, right),
    ensures left == right,
{
    if left < right {
        assert(!mount_window(root, needle, left));
    } else if right < left {
        assert(!mount_window(root, needle, right));
    }
}

pub open spec fn mount_marker_result(root: Seq<u8>, needle: Seq<u8>, result: Option<usize>) -> bool {
    match result {
        Some(start) => first_mount_window(root, needle, start as int),
        None => forall|i: int| !mount_window(root, needle, i),
    }
}

pub open spec fn pod_mount_result(
    root: &str, mount_point: &str, volume: &str, container: &str, result: PodMountEvidence,
) -> bool {
    let root = root.spec_bytes();
    let volume = volume.spec_bytes();
    let container = container.spec_bytes();
    let volume_match = mount_point@ == "/tmp"@
        && exists|i: int| mount_window(root, volume, i);
    let container_match = mount_point@ == "/dev/termination-log"@
        && exists|i: int| first_mount_window(root, container, i)
            && safe_incarnation_result(root.subrange(i + container.len(), root.len() as int), true);
    &&& (result is Volume <==> volume_match)
    &&& (result is Container <==> container_match)
    &&& (result is Other <==> !volume_match && !container_match)
    &&& (result matches PodMountEvidence::Container(start) ==> exists|i: int|
        first_mount_window(root, container, i) && start == i + container.len())
}

pub open spec fn mount_columns_result<'a>(
    fields: Seq<&'a str>, result: Option<MountObservation<'a>>,
) -> bool {
    &&& (result is Some <==> fields.len() >= 5)
    &&& (result matches Some(row) ==> row.root@ == fields[3]@ && row.mount_point@ == fields[4]@)
}

pub open spec fn saw_volume(
    mounts: Seq<MountObservation<'_>>, volumes: &str, containers: &str, end: int,
) -> bool {
    exists|i: int| 0 <= i < end && pod_mount_result(
        (#[trigger] mounts[i]).root, mounts[i].mount_point, volumes, containers,
        PodMountEvidence::Volume)
}

pub open spec fn container_at(
    mounts: Seq<MountObservation<'_>>, i: int, volumes: &str, containers: &str, start: usize,
) -> bool {
    pod_mount_result(mounts[i].root, mounts[i].mount_point, volumes, containers,
        PodMountEvidence::Container(start))
}

pub open spec fn selected_mount(
    mounts: Seq<MountObservation<'_>>, volumes: &str, containers: &str, end: int,
    selected: Option<(usize, usize)>,
) -> bool {
    match selected {
        Some((row, start)) => 0 <= row < end && container_at(mounts, row as int, volumes, containers, start)
            && forall|j: int, later: usize| row < j < end
                ==> !#[trigger] container_at(mounts, j, volumes, containers, later),
        None => forall|i: int, start: usize| 0 <= i < end
            ==> !#[trigger] container_at(mounts, i, volumes, containers, start),
    }
}

proof fn selected_mount_advances(
    mounts: Seq<MountObservation<'_>>, volumes: &str, containers: &str, index: usize,
    selected: Option<(usize, usize)>, evidence: &PodMountEvidence,
)
    requires
        index < mounts.len(),
        selected_mount(mounts, volumes, containers, index as int, selected),
        pod_mount_result(mounts[index as int].root, mounts[index as int].mount_point,
            volumes, containers, *evidence),
    ensures
        selected_mount(mounts, volumes, containers, index as int + 1,
            match evidence {
                PodMountEvidence::Container(start) => Some((index, *start)),
                _ => selected,
            }),
{
    if let PodMountEvidence::Container(start) = evidence {
        assert(container_at(mounts, index as int, volumes, containers, *start));
    } else {
        assert forall|start: usize| !#[trigger] container_at(mounts, index as int, volumes, containers, start) by {};
        match selected {
            Some((row, _)) => {
                assert forall|j: int, later: usize| row < j < index + 1
                    implies !#[trigger] container_at(mounts, j, volumes, containers, later) by {
                    if j == index {
                        assert(!container_at(mounts, index as int, volumes, containers, later));
                    }
                }
            }
            None => {
                assert forall|i: int, start: usize| 0 <= i < index + 1
                    implies !#[trigger] container_at(mounts, i, volumes, containers, start) by {
                    if i == index {
                        assert(!container_at(mounts, index as int, volumes, containers, start));
                    }
                }
            }
        }
    }
}

pub open spec fn latest_container<'a>(
    mounts: Seq<MountObservation<'a>>, volumes: &str, containers: &str, end: int,
    selected: Option<(&'a str, usize)>,
) -> bool {
    match selected {
        Some((root, start)) => exists|i: int| 0 <= i < end
            && #[trigger] container_at(mounts, i, volumes, containers, start)
            && root@ == mounts[i].root@
            && forall|j: int, later: usize| i < j < end
                ==> !#[trigger] container_at(mounts, j, volumes, containers, later),
        None => forall|i: int, start: usize| 0 <= i < end
            ==> !#[trigger] container_at(mounts, i, volumes, containers, start),
    }
}

pub open spec fn select_pod_mount_result<'a>(
    mounts: Seq<MountObservation<'a>>, volumes: &str, containers: &str,
    result: Option<(&'a str, usize)>,
) -> bool {
    if saw_volume(mounts, volumes, containers, mounts.len() as int) {
        latest_container(mounts, volumes, containers, mounts.len() as int, result)
    } else {
        result is None
    }
}

}
