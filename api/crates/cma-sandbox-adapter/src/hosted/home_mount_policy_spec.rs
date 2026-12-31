verus! {

pub open spec fn home_mounts_rule(
    mode: AttachmentHomeMode, home_directory: &str, result: [HomeMount; 3],
) -> bool {
    &&& result@[0].name@ == "cma-home"@
    &&& result@[0].mount_path@ == if mode is Full { "/home"@ } else { home_directory@ }
    &&& result@[0].sub_path@ == "home"@
    &&& result@[1].name@ == "cma-state"@
    &&& result@[1].mount_path@ == "/var/lib/cma-runtime"@
    &&& result@[1].sub_path@ == "state"@
    &&& result@[2].name@ == "cma-transfer"@
    &&& result@[2].mount_path@ == "/var/lib/cma-transfer"@
    &&& result@[2].sub_path@ == "transfer"@
}

}
