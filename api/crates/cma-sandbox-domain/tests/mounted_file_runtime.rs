use cma_sandbox_domain::{
    mounted_file_runtime::{mounted_file_boot, MountedFileHome, MountedFileRefusal},
    status::SandboxStatus,
};

#[test]
fn mounted_file_runtime_keeps_the_boot_and_refusal_order() {
    for stopped in [
        SandboxStatus::Provisioning,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ] {
        assert_eq!(
            mounted_file_boot(stopped, None, None),
            Err(MountedFileRefusal::NotReady)
        );
    }

    assert_eq!(
        mounted_file_boot(SandboxStatus::Active, None, None),
        Err(MountedFileRefusal::Unsupported)
    );
    for home in [
        MountedFileHome {
            released: true,
            receipt_present: true,
            mounts_full_home: true,
        },
        MountedFileHome {
            released: false,
            receipt_present: false,
            mounts_full_home: true,
        },
        MountedFileHome {
            released: false,
            receipt_present: true,
            mounts_full_home: false,
        },
    ] {
        assert_eq!(
            mounted_file_boot(SandboxStatus::Active, Some(home), None),
            Err(MountedFileRefusal::Unsupported)
        );
    }

    let mounted_home = || MountedFileHome {
        released: false,
        receipt_present: true,
        mounts_full_home: true,
    };
    for boot in ["runtime-β", ""] {
        assert_eq!(
            mounted_file_boot(SandboxStatus::Active, Some(mounted_home()), Some(boot)),
            Ok(boot)
        );
    }
    assert_eq!(
        mounted_file_boot(SandboxStatus::Active, Some(mounted_home()), None),
        Err(MountedFileRefusal::NotReady)
    );
}
