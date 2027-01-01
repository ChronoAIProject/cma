//! Admission for file operations that require a retained, fully mounted home.

use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("mounted_file_runtime_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MountedFileHome {
    pub released: bool,
    pub receipt_present: bool,
    pub mounts_full_home: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MountedFileRefusal {
    NotReady,
    Unsupported,
}

// Rule — Require an Active Sandbox, then a retained full home and the original boot ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    mounted_file_runtime_rule(status, &home, boot, &result)
))]
pub fn mounted_file_boot<'a>(
    status: SandboxStatus,
    home: Option<MountedFileHome>,
    boot: Option<&'a str>,
) -> Result<&'a str, MountedFileRefusal> {
    if !status.accepts_work() {
        return Err(MountedFileRefusal::NotReady);
    }
    let Some(home) = home else {
        return Err(MountedFileRefusal::Unsupported);
    };
    if home.released || !home.receipt_present || !home.mounts_full_home {
        return Err(MountedFileRefusal::Unsupported);
    }
    boot.ok_or(MountedFileRefusal::NotReady)
}
