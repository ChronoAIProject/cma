verus! {

pub open spec fn mounted_file_runtime_rule(
    status: SandboxStatus,
    home: &Option<MountedFileHome>,
    boot: Option<&str>,
    result: &Result<&str, MountedFileRefusal>,
) -> bool {
    let available_home = home is Some
        && !home->Some_0.released
        && home->Some_0.receipt_present
        && home->Some_0.mounts_full_home;
    match result {
        Ok(observed) => status is Active && available_home && boot == Some(*observed),
        Err(MountedFileRefusal::Unsupported) => status is Active && !available_home,
        Err(MountedFileRefusal::NotReady) => !(status is Active) || available_home && boot.is_none(),
    }
}

}
