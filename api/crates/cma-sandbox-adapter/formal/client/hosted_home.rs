use cma_sandbox_adapter::attachment_upload_policy::AttachmentHomeMode;
use cma_sandbox_adapter::home_mount_policy::home_mounts;
use vstd::prelude::*;

verus! {

pub fn check_home_mounts(mode: AttachmentHomeMode, path: &str) {
    let plan = home_mounts(mode, path);
    let legacy = home_mounts(AttachmentHomeMode::Legacy, "/home/fixture");
    let empty = home_mounts(AttachmentHomeMode::Empty, "/home/fixture");
    let full = home_mounts(AttachmentHomeMode::Full, "/home/fixture");
    let ghost location = match mode {
        AttachmentHomeMode::Full => "/home"@,
        _ => path@,
    };
    let ghost requested =
        (plan@[0].name@, plan@[0].mount_path@, plan@[0].sub_path@, plan@[1].name@,
         plan@[1].mount_path@, plan@[1].sub_path@, plan@[2].name@, plan@[2].mount_path@,
         plan@[2].sub_path@);
    let ghost expected =
        ("cma-home"@, location, "home"@, "cma-state"@, "/var/lib/cma-runtime"@, "state"@,
         "cma-transfer"@, "/var/lib/cma-transfer"@, "transfer"@);
    assert(requested == expected && legacy@[0].mount_path@ == "/home/fixture"@ && empty@[0].mount_path@ == "/home/fixture"@ && full@[0].mount_path@ == "/home"@); // checks home_mounts_rule with check_home_mounts in hosted_home::layout_retains_the_original_mount_locations_and_order
}

}
