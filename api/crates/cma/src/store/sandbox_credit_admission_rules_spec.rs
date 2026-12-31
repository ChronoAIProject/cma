verus! {

pub open spec fn revive_control_rule(command: SandboxControl, result: bool) -> bool {
    result <==> command is Revive
}

pub open spec fn control_credit_target_rule(
    command: SandboxControl, status: SandboxStatus, result: bool,
) -> bool {
    result <==> (command is Revive && (status is Paused || status is Pausing))
}

pub open spec fn fresh_credit_lookup_rule<T, E>(lookup: &Result<Option<T>, E>, result: bool) -> bool {
    result <==> (lookup is Ok && lookup->Ok_0 is None)
}

pub open spec fn access_revival_credit_rule(
    phase: AgentAccessPhase, operation: Option<&str>, result: bool,
) -> bool {
    result <==> (phase is Reviving && operation is None)
}

pub open spec fn maintenance_image_rule(request: MaintenanceImage, result: Option<&str>) -> bool {
    match request {
        MaintenanceImage::Rotation(image) => result == Some(image),
        MaintenanceImage::FleetRotation(image) => result == Some(image),
        MaintenanceImage::Custom(image) => result == Some(image),
        _ => result is None,
    }
}

pub open spec fn rotation_credit_rule(
    target: Option<&str>, status: SandboxStatus, result: bool,
) -> bool {
    result <==> (target is Some && (status is Active || status is Paused))
}


}
