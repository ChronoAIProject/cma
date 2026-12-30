verus! {

pub open spec fn retiring_grace_allowed_rule(shape: RetiringPodShape<'_>, entrypoint: &str) -> bool {
    let standard = shape.runtime_name.is_some() && shape.runtime_name->Some_0@ == "runtime"@
        && shape.entrypoint.is_some() && shape.entrypoint->Some_0@ == entrypoint@;
    let independent = !shape.share_process_namespace && !shape.host_pid;
    let ordinary = !shape.runtime_lifecycle_hook && !shape.persistent_init_or_hook;
    standard && independent && ordinary
        && shape.grace_seconds.is_some() && shape.grace_seconds->Some_0 > 15
}

}
