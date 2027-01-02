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

pub open spec fn fresh_grant_policy_rule<T>(policy: Option<&T>, result: bool) -> bool {
    result <==> policy is Some
}

pub open spec fn retained_grant_credit_rule(
    stored: RetainedGrantRequest, requested: RetainedGrantRequest,
    has_receipt: bool, has_abort: bool, result: bool,
) -> bool {
    result <==> {
        &&& stored.sandbox@ == requested.sandbox@
        &&& stored.owner@ == requested.owner@
        &&& stored.expected_revision == requested.expected_revision
        &&& stored.grant@ == requested.grant@
        &&& stored.policy_revision == requested.policy_revision
        &&& stored.predecessor_uid@ == requested.predecessor_uid@
        &&& stored.predecessor_version@ == requested.predecessor_version@
        &&& stored.predecessor_request@ == requested.predecessor_request@
        &&& stored.predecessor_home@ == requested.predecessor_home@
        &&& stored.predecessor_image@ == requested.predecessor_image@
        &&& stored.predecessor_generation == requested.predecessor_generation
        &&& stored.predecessor_journal == requested.predecessor_journal
        &&& stored.target_image@ == requested.target_image@
        &&& stored.target_config@ == requested.target_config@
        &&& stored.journal_recovery == requested.journal_recovery
        &&& !has_receipt
        &&& !has_abort
    }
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

pub open spec fn launch_repair_credit_rule(
    observed_owner: &str, candidate_owner: &str,
    observed_origin: &SandboxOrigin, candidate_origin: &SandboxOrigin,
    observed_revision: u64, expected_revision: u64, repairable: bool, result: bool,
) -> bool {
    let same_origin = match (observed_origin, candidate_origin) {
        (SandboxOrigin::Manual, SandboxOrigin::Manual) => true,
        (SandboxOrigin::Trigger { launch_id: a }, SandboxOrigin::Trigger { launch_id: b }) => a@ == b@,
        (SandboxOrigin::Lifecycle { operation_id: a }, SandboxOrigin::Lifecycle { operation_id: b }) => a@ == b@,
        _ => false,
    };
    result <==> (observed_owner@ == candidate_owner@ && same_origin
        && observed_revision == expected_revision && repairable)
}

}
