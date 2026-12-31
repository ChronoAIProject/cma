use super::attachment_upload_policy::AttachmentHomeMode;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_mount_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const TRANSFER_ROOT: &str = "/var/lib/cma-transfer";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HomeMount<'a> {
    pub name: &'static str,
    pub mount_path: &'a str,
    pub sub_path: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_mounts_rule(mode, home_directory, result)))]
pub fn home_mounts(mode: AttachmentHomeMode, home_directory: &str) -> [HomeMount<'_>; 3] {
    let home = match mode {
        AttachmentHomeMode::Full => "/home",
        AttachmentHomeMode::Legacy | AttachmentHomeMode::Empty => home_directory,
    };
    [
        HomeMount {
            name: "cma-home",
            mount_path: home,
            sub_path: "home",
        },
        HomeMount {
            name: "cma-state",
            mount_path: "/var/lib/cma-runtime",
            sub_path: "state",
        },
        HomeMount {
            name: "cma-transfer",
            mount_path: TRANSFER_ROOT,
            sub_path: "transfer",
        },
    ]
}
