//! Pod-scoped container incarnation proof for verified AM termination.
//!
//! A live AM process holds a kernel-enforced exclusive advisory lock on a
//! pod-local `emptyDir` file under `/tmp` for its entire lifetime. Only after
//! that process exits or is killed by SIGKILL does the kernel release the lock,
//! allowing the restarted PID-1 container incarnation in the exact same
//! Kubernetes Pod UID to acquire it and prove that the exact prior member
//! incarnation recorded inside the file has terminated.
//!
//! Whenever any precondition is absent (not PID 1, missing `CHRONO_AM_POD_UID`,
//! `/tmp` not mounted from that Pod's volumes, `/dev/termination-log` not bound
//! to that Pod's container incarnation, or another live process holding the
//! lock), this returns `IncarnationClaim::Unavailable` so callers safely fall
//! back to lease expiry.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("incarnation_spec.rs");

static HELD_INCARNATION_LOCK: OnceLock<File> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorIncarnation {
    pub instance_id: String,
    pub container_incarnation: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcquiredIncarnation {
    pub pod_uid: String,
    pub container_incarnation: String,
    pub prior: Option<PriorIncarnation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IncarnationClaim {
    Acquired(AcquiredIncarnation),
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LockRecord {
    pod_uid: String,
    container_incarnation: String,
    instance_id: String,
}

// formal: blocked — The process and filesystem ports supply the lock and observations for incarnation_claim_allowed and prior_incarnation_matches. | agent_ownership::incarnation::tests::live_incumbent_lock_prevents_false_termination_proof
pub fn claim_process_incarnation(
    instance_id: &str,
    configure_open: impl FnOnce(&mut OpenOptions),
) -> IncarnationClaim {
    if HELD_INCARNATION_LOCK.get().is_some() {
        return IncarnationClaim::Unavailable;
    }
    let Some(pod_uid) = std::env::var("CHRONO_AM_POD_UID")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| safe_token(value))
    else {
        return IncarnationClaim::Unavailable;
    };
    let Ok(mountinfo) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return IncarnationClaim::Unavailable;
    };
    match claim_in_dir(
        std::process::id(),
        &pod_uid,
        &mountinfo,
        Path::new("/tmp"),
        instance_id,
        configure_open,
    ) {
        Some((acquired, file)) => {
            if HELD_INCARNATION_LOCK.set(file).is_err() {
                return IncarnationClaim::Unavailable;
            }
            IncarnationClaim::Acquired(acquired)
        }
        None => IncarnationClaim::Unavailable,
    }
}

// formal: blocked — Acquire and retain the filesystem lock while applying incarnation_claim_allowed, mount evidence and prior_incarnation_matches. | agent_ownership::incarnation::tests::live_incumbent_lock_prevents_false_termination_proof
fn claim_in_dir(
    pid: u32,
    pod_uid: &str,
    mountinfo: &str,
    lock_dir: &Path,
    instance_id: &str,
    configure_open: impl FnOnce(&mut OpenOptions),
) -> Option<(AcquiredIncarnation, File)> {
    if !incarnation_claim_allowed(pid, pod_uid, instance_id) {
        return None;
    }
    let container_incarnation = verify_pod_mountinfo(mountinfo, pod_uid)?;
    let path = lock_file_path(lock_dir, pod_uid);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    configure_open(&mut options);
    let mut file = options.open(&path).ok()?;
    if file.try_lock().is_err() {
        return None;
    }
    let mut existing = String::new();
    let prior = if file.read_to_string(&mut existing).is_ok() {
        serde_json::from_str::<LockRecord>(existing.trim())
            .ok()
            .filter(|record| {
                prior_incarnation_matches(
                    IncarnationIdentity {
                        pod_uid,
                        container_incarnation: &container_incarnation,
                        instance_id,
                    },
                    IncarnationIdentity {
                        pod_uid: &record.pod_uid,
                        container_incarnation: &record.container_incarnation,
                        instance_id: &record.instance_id,
                    },
                )
            })
            .map(|record| PriorIncarnation {
                instance_id: record.instance_id,
                container_incarnation: record.container_incarnation,
            })
    } else {
        None
    };
    let current = LockRecord {
        pod_uid: pod_uid.to_owned(),
        container_incarnation: container_incarnation.clone(),
        instance_id: instance_id.to_owned(),
    };
    let encoded = serde_json::to_vec(&current).ok()?;
    file.set_len(0).ok()?;
    file.seek(SeekFrom::Start(0)).ok()?;
    file.write_all(&encoded).ok()?;
    file.sync_data().ok()?;
    Some((
        AcquiredIncarnation {
            pod_uid: pod_uid.to_owned(),
            container_incarnation,
            prior,
        },
        file,
    ))
}

// formal: no decision — Format the path beneath the supplied lock directory.
fn lock_file_path(lock_dir: &Path, pod_uid: &str) -> PathBuf {
    lock_dir.join(format!("cma-am-incarnation-{pod_uid}.lock"))
}

// formal: core — Tokenize each kernel row, refuse malformed columns through mount_columns and copy the exact suffix selected by select_pod_mount. | agent_ownership::incarnation::select_pod_mount
fn verify_pod_mountinfo(mountinfo: &str, pod_uid: &str) -> Option<String> {
    let volumes_needle = format!("/pods/{pod_uid}/volumes/");
    let containers_needle = format!("/pods/{pod_uid}/containers/");
    let mut mounts = Vec::new();
    for line in mountinfo.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        mounts.push(mount_columns(&fields)?);
    }
    let (row, start) = select_pod_mount(&mounts, &volumes_needle, &containers_needle)?;
    // A valid incarnation starts with an ASCII token and is a UTF-8 suffix.
    Some(mounts[row].root[start..].to_owned())
}

/// The existing root and mount point columns of one mount table row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MountObservation<'a> {
    pub root: &'a str,
    pub mount_point: &'a str,
}

// Rule — A mount row has a root and mount point only when its fourth and fifth columns exist.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mount_columns_result(fields@, result)))]
pub fn mount_columns<'a>(fields: &[&'a str]) -> Option<MountObservation<'a>> {
    if fields.len() < 5 {
        return None;
    }
    Some(MountObservation {
        root: fields[3],
        mount_point: fields[4],
    })
}

// Rule — Require a Pod volume and select the last qualifying termination-log row and its suffix offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures select_pod_mount_result(mounts@, volumes_needle, containers_needle, result)))]
pub fn select_pod_mount(
    mounts: &[MountObservation<'_>],
    volumes_needle: &str,
    containers_needle: &str,
) -> Option<(usize, usize)> {
    let mut scoped = false;
    let mut selected = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= mounts.len(),
        scoped == saw_volume(mounts@, volumes_needle, containers_needle, index as int),
        selected_mount(mounts@, volumes_needle, containers_needle, index as int, selected),
        decreases mounts.len() - index,
    ))]
    while index < mounts.len() {
        let mount = mounts[index];
        let evidence = pod_mount_evidence(
            mount.root,
            mount.mount_point,
            volumes_needle,
            containers_needle,
        );
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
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

            selected_mount_advances(mounts@, volumes_needle, containers_needle, index, selected, &evidence);
        }
        match evidence {
            PodMountEvidence::Volume => scoped = true,
            PodMountEvidence::Container(start) => selected = Some((index, start)),
            PodMountEvidence::Other => {}
        }
        index += 1;
    }
    if scoped {
        selected
    } else {
        None
    }
}

/// The one contribution this mount can make to an incarnation proof.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PodMountEvidence {
    Volume,
    Container(usize),
    Other,
}

// Rule — A matching Pod volume proves the temporary mount. A matching termination log names the validated suffix after the first exact Pod container marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pod_mount_result(root, mount_point, volumes_needle, containers_needle, result)))]
pub fn pod_mount_evidence(
    root: &str,
    mount_point: &str,
    volumes_needle: &str,
    containers_needle: &str,
) -> PodMountEvidence {
    let root = root.as_bytes();
    if mount_point == "/tmp" {
        if first_mount_marker(root, volumes_needle.as_bytes()).is_some() {
            return PodMountEvidence::Volume;
        }
    } else if mount_point == "/dev/termination-log" {
        let needle = containers_needle.as_bytes();
        if let Some(offset) = first_mount_marker(root, needle) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(first_mount_window(root@, needle@, offset as int));
                assert(mount_window(root@, needle@, offset as int));
                assert(offset as int + needle.len() <= root.len());
            }
            let start = offset + needle.len();
            if safe_incarnation(&root[start..root.len()]) {
                return PodMountEvidence::Container(start);
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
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

                assert forall|other: int| #[trigger] first_mount_window(root@, needle@, other)
                    implies !safe_incarnation_result(
                        root@.subrange(other + needle.len(), root.len() as int), true) by {
                    first_mount_window_unique(root@, needle@, offset as int, other);
                }
            }
        }
    }
    PodMountEvidence::Other
}

// Rule — Return the earliest exact occurrence of a nonempty mount marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mount_marker_result(root@, needle@, result)))]
pub fn first_mount_marker(root: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > root.len() {
        return None;
    }
    let last = root.len() - needle.len();
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        start <= last + 1, needle.len() > 0, last + needle.len() == root.len(),
        forall|i: int| 0 <= i < start ==> !mount_window(root@, needle@, i),
        decreases last + 1 - start,
    ))]
    while start <= last {
        let mut offset = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            offset <= needle.len(), start + needle.len() <= root.len(),
            forall|i: int| 0 <= i < offset ==> root@[start as int + i] == #[trigger] needle@[i],
            decreases needle.len() - offset,
        ))]
        while offset < needle.len() && root[start + offset] == needle[offset] {
            offset += 1;
        }
        if offset == needle.len() {
            return Some(start);
        }
        start += 1;
    }
    None
}

/// Identity recorded under the local process lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct IncarnationIdentity<'a> {
    pub pod_uid: &'a str,
    pub container_incarnation: &'a str,
    pub instance_id: &'a str,
}

// Rule — Only PID 1 with a valid Pod token and a nonempty instance within the byte limit can attempt the lock.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures incarnation_claim_result(pid, pod_uid, instance_id, result)))]
pub fn incarnation_claim_allowed(pid: u32, pod_uid: &str, instance_id: &str) -> bool {
    let instance = instance_id.as_bytes();
    pid == 1 && safe_token(pod_uid) && !instance.is_empty() && instance.len() <= 128
}

// Rule — Termination evidence must name this Pod, a different well-formed incarnation and a different nonempty instance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prior_incarnation_result(current, prior, result)))]
pub fn prior_incarnation_matches(
    current: IncarnationIdentity<'_>,
    prior: IncarnationIdentity<'_>,
) -> bool {
    prior.pod_uid == current.pod_uid
        && safe_incarnation(prior.container_incarnation.as_bytes())
        && prior.container_incarnation != current.container_incarnation
        && !prior.instance_id.as_bytes().is_empty()
        && prior.instance_id != current.instance_id
}

// Rule — A Pod token consists of one to 128 ASCII letters, digits, hyphens or underscores.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures safe_token_result(value, result)))]
pub fn safe_token(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= bytes.len(), bytes@ == value.spec_bytes(), 0 < bytes.len() <= 128, token_prefix(bytes@, index as int), decreases bytes.len() - index))]
    while index < bytes.len() {
        if !token_byte(bytes[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — An incarnation has exactly one slash separating two valid tokens.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures safe_incarnation_result(bytes@, result)))]
pub fn safe_incarnation(bytes: &[u8]) -> bool {
    let mut divider = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= bytes.len(), incarnation_prefix(bytes@, index as int, divider), decreases bytes.len() - index))]
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'/' {
            if divider.is_some() {
                return false;
            }
            divider = Some(index);
        } else if !token_byte(byte) {
            return false;
        }
        index += 1;
    }
    let Some(divider) = divider else {
        return false;
    };
    let tail_len = bytes.len() - divider - 1;
    divider > 0 && divider <= 128 && tail_len > 0 && tail_len <= 128
}

// Rule — Identify exactly the ASCII token alphabet.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures token_byte_result(byte, result)))]
pub fn token_byte(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'-' | b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_mountinfo(pod_uid: &str, incarnation: &str) -> String {
        format!(
            "5771 5763 253:1 /var/lib/kubelet/pods/{pod_uid}/volumes/kubernetes.io~empty-dir/tmp /tmp rw,relatime - ext4 /dev/vda1 rw\n\
             5773 5766 253:1 /var/lib/kubelet/pods/{pod_uid}/containers/api/{incarnation} /dev/termination-log rw,relatime - ext4 /dev/vda1 rw\n"
        )
    }

    #[test]
    fn live_incumbent_lock_prevents_false_termination_proof() {
        let dir = std::env::temp_dir().join(format!("cma-incarnation-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let pod = "6ecba8f6-886d-4e7f-a89f-74a163f5c77f";
        let m1 = fixture_mountinfo(pod, "aaaa1111");
        let m2 = fixture_mountinfo(pod, "bbbb2222");

        let (first, held) = claim_in_dir(1, pod, &m1, &dir, "am-1", |_| {}).unwrap();
        assert_eq!(first.prior, None);
        assert_eq!(first.container_incarnation, "api/aaaa1111");

        // While am-1 is alive and holds its kernel lock, am-2 cannot prove termination.
        assert!(claim_in_dir(1, pod, &m2, &dir, "am-2", |_| {}).is_none());
        // Non-PID-1 or non-pod /tmp also yields no proof.
        assert!(claim_in_dir(42, pod, &m2, &dir, "am-2", |_| {
            panic!("an invalid process must refuse before configuring a file open");
        }).is_none());

        // Dropping the lock simulates kernel FD cleanup on process exit / SIGKILL.
        drop(held);

        // Same container incarnation does not prove a container restart.
        let (same, held_same) = claim_in_dir(1, pod, &m1, &dir, "am-same", |_| {}).unwrap();
        assert_eq!(same.prior, None);
        drop(held_same);

        // New container incarnation under the exact same pod UID proves prior termination.
        let (second, _held2) = claim_in_dir(1, pod, &m2, &dir, "am-2", |_| {}).unwrap();
        assert_eq!(
            second.prior,
            Some(PriorIncarnation {
                instance_id: "am-same".into(),
                container_incarnation: "api/aaaa1111".into(),
            })
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Only an exact process-incarnation termination marker can preempt a live
/// operation lease. Membership expiry alone leaves the fallback lease in force.
// formal: no decision — Emit the fixed MongoDB filter for a nonempty termination marker and a server-expired date.
pub fn terminated_incarnation_filter() -> mongodb::bson::Document {
    mongodb::bson::doc! {
        "terminated_by_incarnation": { "$type": "string", "$ne": "" },
        "expires_at": { "$type": "date" },
        "$expr": { "$lte": ["$expires_at", "$$NOW"] },
    }
}
