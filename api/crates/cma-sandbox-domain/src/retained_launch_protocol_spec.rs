verus! {

pub open spec fn retained_launch_protocol_rule(
    left: &LaunchInputProtocolView<'_>, right: &LaunchInputProtocolView<'_>, equal: bool,
) -> bool {
    equal == ((left.schema_version, left.launch_id@, left.command_fingerprint@,
        left.created_at@, left.initiation_sha256@)
        == (right.schema_version, right.launch_id@, right.command_fingerprint@,
            right.created_at@, right.initiation_sha256@))
}

pub open spec fn retained_launch_binding_rule(
    stored: &LaunchInputProtocolView<'_>, launch_id: &str, command_fingerprint: &str,
    created_at: &str, binds: bool,
) -> bool {
    binds == ((stored.schema_version, stored.launch_id@, stored.command_fingerprint@,
        stored.created_at@) == (1u16, launch_id@, command_fingerprint@, created_at@))
}

}
