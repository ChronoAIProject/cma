use cma_sandbox_domain::{
    mounted_file_runtime::{mounted_file_boot, MountedFileHome, MountedFileRefusal},
    status::SandboxStatus,
};
use vstd::prelude::*;

verus! {

pub fn keep_the_original_boot_and_refusal_order(boot: &str) {
    let ready = MountedFileHome {
        released: false,
        receipt_present: true,
        mounts_full_home: true,
    };
    let opened = mounted_file_boot(SandboxStatus::Active, Some(ready), Some(boot));
    assert(opened == Ok(boot)); // checks mounted_file_runtime_rule with keep_the_original_boot_and_refusal_order in mounted_file_runtime::mounted_file_runtime_keeps_the_boot_and_refusal_order
    let stopped = mounted_file_boot(SandboxStatus::Paused, None, Some(boot));
    assert(stopped == Err(MountedFileRefusal::NotReady));
    let missing = mounted_file_boot(SandboxStatus::Active, None, None);
    assert(missing == Err(MountedFileRefusal::Unsupported));
    let released = MountedFileHome {
        released: true,
        receipt_present: true,
        mounts_full_home: true,
    };
    let retired = mounted_file_boot(SandboxStatus::Active, Some(released), Some("retired"));
    assert(retired == Err(MountedFileRefusal::Unsupported));
    let ready = MountedFileHome {
        released: false,
        receipt_present: true,
        mounts_full_home: true,
    };
    let missing_boot = mounted_file_boot(SandboxStatus::Active, Some(ready), None);
    assert(missing_boot == Err(MountedFileRefusal::NotReady));
}

}
