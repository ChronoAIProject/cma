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

static HELD_INCARNATION_LOCK: OnceLock<File> = OnceLock::new();

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PriorIncarnation {
    pub instance_id: String,
    pub container_incarnation: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AcquiredIncarnation {
    pub pod_uid: String,
    pub container_incarnation: String,
    pub prior: Option<PriorIncarnation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum IncarnationClaim {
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

pub(super) fn claim_process_incarnation(instance_id: &str) -> IncarnationClaim {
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

fn claim_in_dir(
    pid: u32,
    pod_uid: &str,
    mountinfo: &str,
    lock_dir: &Path,
    instance_id: &str,
) -> Option<(AcquiredIncarnation, File)> {
    if pid != 1 || !safe_token(pod_uid) || instance_id.is_empty() || instance_id.len() > 128 {
        return None;
    }
    let container_incarnation = verify_pod_mountinfo(mountinfo, pod_uid)?;
    let path = lock_file_path(lock_dir, pod_uid);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(&path).ok()?;
    if file.try_lock().is_err() {
        return None;
    }
    let mut existing = String::new();
    let prior = if file.read_to_string(&mut existing).is_ok() {
        serde_json::from_str::<LockRecord>(existing.trim())
            .ok()
            .filter(|record| {
                record.pod_uid == pod_uid
                    && safe_incarnation(&record.container_incarnation)
                    && record.container_incarnation != container_incarnation
                    && !record.instance_id.is_empty()
                    && record.instance_id != instance_id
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

fn lock_file_path(lock_dir: &Path, pod_uid: &str) -> PathBuf {
    lock_dir.join(format!("cma-am-incarnation-{pod_uid}.lock"))
}

fn verify_pod_mountinfo(mountinfo: &str, pod_uid: &str) -> Option<String> {
    let volumes_needle = format!("/pods/{pod_uid}/volumes/");
    let containers_needle = format!("/pods/{pod_uid}/containers/");
    let mut tmp_is_pod_scoped = false;
    let mut container_incarnation = None;
    for line in mountinfo.lines() {
        let mut fields = line.split_whitespace();
        let _mount_id = fields.next()?;
        let _parent_id = fields.next()?;
        let _major_minor = fields.next()?;
        let root = fields.next()?;
        let mount_point = fields.next()?;
        if mount_point == "/tmp" && root.contains(&volumes_needle) {
            tmp_is_pod_scoped = true;
        } else if mount_point == "/dev/termination-log" {
            if let Some((_, rest)) = root.split_once(&containers_needle) {
                let mut parts = rest.split('/');
                let container = parts.next().unwrap_or_default();
                let id = parts.next().unwrap_or_default();
                if parts.next().is_none() && safe_token(container) && safe_token(id) {
                    container_incarnation = Some(format!("{container}/{id}"));
                }
            }
        }
    }
    if tmp_is_pod_scoped {
        container_incarnation
    } else {
        None
    }
}

fn safe_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn safe_incarnation(value: &str) -> bool {
    let Some((container, id)) = value.split_once('/') else {
        return false;
    };
    safe_token(container) && safe_token(id)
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

        let (first, held) = claim_in_dir(1, pod, &m1, &dir, "am-1").unwrap();
        assert_eq!(first.prior, None);
        assert_eq!(first.container_incarnation, "api/aaaa1111");

        // While am-1 is alive and holds its kernel lock, am-2 cannot prove termination.
        assert!(claim_in_dir(1, pod, &m2, &dir, "am-2").is_none());
        // Non-PID-1 or non-pod /tmp also yields no proof.
        assert!(claim_in_dir(42, pod, &m2, &dir, "am-2").is_none());

        // Dropping the lock simulates kernel FD cleanup on process exit / SIGKILL.
        drop(held);

        // Same container incarnation does not prove a container restart.
        let (same, held_same) = claim_in_dir(1, pod, &m1, &dir, "am-same").unwrap();
        assert_eq!(same.prior, None);
        drop(held_same);

        // New container incarnation under the exact same pod UID proves prior termination.
        let (second, _held2) = claim_in_dir(1, pod, &m2, &dir, "am-2").unwrap();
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
pub(in crate::store) fn terminated_incarnation_filter() -> mongodb::bson::Document {
    mongodb::bson::doc! {
        "terminated_by_incarnation": { "$type": "string", "$ne": "" },
        "expires_at": { "$type": "date" },
        "$expr": { "$lte": ["$expires_at", "$$NOW"] },
    }
}
