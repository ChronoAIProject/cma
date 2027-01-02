verus! {

pub open spec fn interruption_record_rule(detected: Option<u64>, memory_limit_mib: u32, valid: bool) -> bool {
    valid == (detected is Some && memory_limit_mib > 0)
}

pub open spec fn retained_resource_version_rule(version: &str, valid: bool) -> bool {
    valid == (version@.len() > 0 && version.spec_bytes().len() <= 512
        && !cma_sandbox_domain::home_recovery::has_control_character(version@))
}

pub open spec fn runtime_update_terminal_rule(completed: Option<&str>, failed: Option<&str>, terminal: bool) -> bool {
    terminal == (completed is Some || failed is Some)
}

pub open spec fn legacy_settled_update_rule(facts: LegacySettledUpdate, settled: bool) -> bool {
    settled == (facts.rollback_settled
        && (facts.status is Active || facts.status is Paused)
        && !facts.has_operation && facts.started && facts.has_failure && !facts.has_retained_transition)
}

pub open spec fn failed_revive_candidate_rule(
    kind: MajorOpKind, phase: OpExecPhase, originating_fence: u64, candidate: bool,
) -> bool {
    candidate == (kind is ReviveSandbox && phase is Executing && originating_fence > 0)
}

pub open spec fn failed_revive_deadline_rule(
    detected_seconds: Option<u64>, budget_ms: u128, deadline_ms: i64, matches: bool,
) -> bool {
    matches == (detected_seconds matches Some(seconds)
        && deadline_ms as int == seconds as int * 1_000 + budget_ms as int)
}

pub open spec fn explicitly_managed_image_rule(
    origin: Option<SandboxRuntimeImageOrigin>, managed: bool,
) -> bool {
    managed == (origin matches Some(kind) && (kind is ManagedDesktop || kind is ManagedMachine))
}

pub open spec fn trigger_machine_image_usable(origin: RecordedImageOrigin<'_>) -> bool {
    &&& origin.trigger
    &&& origin.explicit matches Some(SandboxRuntimeImageOrigin::ManagedMachine)
    &&& origin.profile_image is None
    &&& !origin.has_custom_runtime
    &&& origin.machine_image matches Some(pin) && pin@.len() > 0
}

pub open spec fn recorded_trigger_machine_image_rule(
    origin: RecordedImageOrigin<'_>, image: Option<&str>,
) -> bool {
    if trigger_machine_image_usable(origin) {
        image == origin.machine_image
    } else {
        image is None
    }
}

pub open spec fn recorded_image_origin_rule(
    origin: RecordedImageOrigin<'_>, result: Result<(), ImageOriginRefusal>,
) -> bool {
    let ordinary_ok = origin.explicit is None
        || (origin.lifecycle && (origin.profile_image matches Some(pin) && pin@.len() > 0)
            && (!origin.has_custom_runtime || !explicitly_managed_image_rule(origin.explicit, true)));
    match result {
        Ok(_) => if origin.machine_image is Some { trigger_machine_image_usable(origin) } else { ordinary_ok },
        Err(ImageOriginRefusal::TriggerMachineImage) =>
            origin.machine_image is Some && !trigger_machine_image_usable(origin),
        Err(ImageOriginRefusal::RuntimeImageOrigin) => origin.machine_image is None && !ordinary_ok,
    }
}

pub open spec fn runtime_update_header_rule<'a>(
    checked: Option<u64>, version: &'a str, observed: Option<&'a str>,
) -> bool {
    match observed {
        Some(value) => checked is Some && value@ == version@,
        None => checked is None,
    }
}

pub open spec fn runtime_update_version_rule(version: &str, valid: bool) -> bool {
    valid == (cma_types::resource_access::has_non_whitespace(version@)
        && version.spec_bytes().len() <= 512
        && !cma_sandbox_domain::home_recovery::has_control_character(version@))
}

pub open spec fn optional_update_time_rule(parsed: Option<Option<u64>>, valid: bool) -> bool {
    valid == (parsed is None || (parsed matches Some(value) && value is Some))
}

pub open spec fn runtime_update_end_rule(
    started: bool, completed: bool, failed: bool, has_failure: bool, valid: bool,
) -> bool {
    valid == ((completed ==> started && !has_failure && !failed)
        && (failed ==> started && has_failure && !completed))
}

pub open spec fn suspended_runtime_generation_rule(generation: Option<u64>, high_water: u64, valid: bool) -> bool {
    valid == (generation matches Some(value) && 0 < value <= high_water)
}

pub open spec fn suspended_runtime_status_rule(status: SandboxStatus, valid: bool) -> bool {
    valid == (status is Paused || status is Reviving || status is Rotating || status is Failed || status is Retiring)
}

pub open spec fn suspended_runtime_choice_rule<T>(
    suspended: Option<T>, has_runtime: bool, result: Result<Option<T>, ()>,
) -> bool {
    match result {
        Err(_) => suspended is Some && has_runtime,
        Ok(selected) => selected == suspended && (suspended is Some ==> !has_runtime),
    }
}

pub open spec fn suspended_runtime_home_rule(home: Option<(bool, bool)>, valid: bool) -> bool {
    valid == (home matches Some((released, attached)) && !released && attached)
}

pub open spec fn runtime_update_settled_rule(observed: Option<(bool, bool)>, settled: bool) -> bool {
    settled == (observed is None || (observed matches Some((terminal, legacy)) && (terminal || legacy)))
}

#[verifier::prophetic]
pub open spec fn open_runtime_update_has_one_answer<T, F: FnOnce() -> Option<T>>(read: F) -> bool {
    &&& read.requires(())
    &&& exists |answer: Option<T>| #[trigger] read.ensures((), answer)
    &&& forall |first: Option<T>, other: Option<T>|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), other) ==> first == other
}

#[verifier::prophetic]
pub open spec fn open_runtime_update_rule<T, F: FnOnce() -> Option<T>>(
    settled: bool, read: F, request: Option<T>,
) -> bool {
    if settled {
        request is None
    } else {
        read.ensures((), request)
    }
}

pub open spec fn retained_transition_header_rule(header: RetainedTransitionHeader<'_>, valid: bool) -> bool {
    valid == (
        header.sandbox@ == header.original_sandbox@ && header.owner@ == header.original_owner@
        && header.expected_revision < header.revision && !header.automatic && header.started
        && header.update_target@ == header.request_target@
        && header.predecessor < header.successor <= header.high_water
    )
}

pub open spec fn retained_transition_recheck_rule(status: SandboxStatus, completed: bool, required: bool) -> bool {
    required == (!completed && status is Reviving)
}

pub open spec fn retained_transition_custody_rule(
    lease: Option<RetainedTransitionLease<'_>>, operation: &str, followup: Option<&str>, target: &str,
    successor: u64, high_water: u64, suspended: bool, next: RetainedTransitionCustody,
) -> bool {
    let exact = lease matches Some(recorded)
        && recorded.operation@ == operation@ && recorded.kind is ReviveSandbox
        && (followup matches Some(image) && image@ == target@) && successor == high_water;
    let check = lease matches Some(recorded) && recorded.phase is Executing && suspended;
    &&& (next is Refuse) == !exact
    &&& (next is CheckSuspended) == (exact && check)
    &&& (next is Complete) == (exact && !check)
}

pub open spec fn retained_source_identity_rule(
    policy: u64, grant_valid: bool, uid: Option<&str>, original_uid: &str, valid: bool,
) -> bool {
    valid == (policy > 0 && grant_valid && (uid matches Some(actual) && actual@ == original_uid@))
}

pub open spec fn retained_source_binding_rule(
    home: &str, expected_home: &str, generation: Option<u64>, expected_generation: u64,
    image: &str, expected_image: &str, valid: bool,
) -> bool {
    valid == (home@ == expected_home@ && generation == Some(expected_generation) && image@ == expected_image@)
}

pub open spec fn retained_source_change_rule(
    old_image: &str, image: &str, old_journal: bool, journal: bool, changed: bool,
) -> bool {
    changed == !(old_image@ == image@ && old_journal == journal)
}

pub open spec fn failed_provision_generations_rule(
    reserved: u64, high_water: u64, source: Option<u64>, home_source: u64, valid: bool,
) -> bool {
    valid == (reserved == high_water && source == Some(home_source) && home_source < reserved)
}

pub open spec fn failed_provision_record_rule(record: FailedProvisionRecord<'_>, valid: bool) -> bool {
    valid == (record.status is Failed && record.owner@ == record.original_owner@
        && (record.failure_class matches Some(class) && class@ == "provisioning_failed"@)
        && !(record.has_runtime || record.has_work_lease || record.has_provision || record.has_home_recovery)
        && record.same_source
        && (record.home_unreleased matches Some(unreleased) && unreleased)
        && !(record.has_unpublished_recovery || record.attempted_unpublished_recovery))
}

}
