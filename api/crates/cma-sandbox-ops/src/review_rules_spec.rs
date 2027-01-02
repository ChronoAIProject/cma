verus! {
pub open spec fn bound_inspection_rule(identity: bool, running: bool, home_required: bool, process: Option<Result<bool,()>>, result: BoundInspection) -> bool {
    let exact = identity && running;
    let verified = process is Some && process->Some_0 is Ok;
    match result {
        BoundInspection::RuntimeRefused => !exact,
        BoundInspection::Ready => exact && (!home_required || verified && process->Some_0->Ok_0),
        BoundInspection::MissingStatus => exact && home_required && process.is_none(),
        BoundInspection::InvalidIdentity => exact && home_required && process is Some && process->Some_0 is Err,
        BoundInspection::Replaced => exact && home_required && verified && !process->Some_0->Ok_0,
    }
}
pub open spec fn retained_check_rule(authority: bool, image_supported: bool, status: Option<(bool,bool)>, result: RecoveryCheck) -> bool {
    let qualified = authority && image_supported;
    let foreign_status = status.is_some() && !status.unwrap().0;
    match result {
        RecoveryCheck::AuthorityChanged => !authority || (qualified && foreign_status),
        RecoveryCheck::UnsupportedImage => authority && !image_supported,
        RecoveryCheck::Ready => qualified && status == Some((true,true)),
        RecoveryCheck::EvidenceUnavailable => qualified && (status.is_none() || status == Some((true,false))),
    }
}
pub open spec fn startup_admission_rule(state: HoldState, result: StartupAdmission) -> bool {
    match state {
        HoldState::Absent => result == StartupAdmission::Proceed,
        HoldState::Resuming { ready } => (result == StartupAdmission::Proceed && ready) || (result == StartupAdmission::Hold && !ready),
        HoldState::Closed { decision } => result == decision,
    }
}
pub open spec fn keep_hold_entry_rule(resuming: bool, permit: bool, fresh_closed: bool, fresh_resume: bool, result: bool) -> bool {
    result == ((resuming && fresh_resume) || (!resuming && (permit || fresh_closed)))
}
pub open spec fn permanent_quota_code_rule(code: &str, result: bool) -> bool {
    result == (code@ == "insufficient_quota"@ || code@ == "billing_hard_limit_reached"@ || code@ == "billing_not_active"@)
}
pub open spec fn reserved_generation_rule(reserved: Option<u64>, legacy: bool, high_water: u64, result: Option<u64>) -> bool {
    (reserved.is_some() && result == reserved)
    || (reserved.is_none() && legacy && result == Some(high_water))
    || (reserved.is_none() && !legacy && result.is_none())
}
pub open spec fn reserved_drift_rule(spec_matches: bool, image_matches: bool, result: bool) -> bool {
    result == (spec_matches && image_matches)
}
pub open spec fn unpublished_generation_rule(base: u64, source: Option<u64>, exact_binding: bool, result: Option<u64>) -> bool {
    (source.is_none() && result == Some(base))
    || (source.is_some() && exact_binding && result == source)
    || (source.is_some() && !exact_binding && result.is_none())
}
pub open spec fn hydration_decision_rule(native: bool, verify_boot: bool, boot: Option<&str>, result: Hydration) -> bool {
    match result {
        Hydration::Skip => !native,
        Hydration::MissingBoot => native && verify_boot && boot.is_none(),
        Hydration::Hydrate(None) => native && !verify_boot,
        Hydration::Hydrate(Some(original)) => native && verify_boot && boot.is_some() && original@ == boot.unwrap()@,
    }
}
pub open spec fn observation_action_rule(no_list: bool, kind: ObservationKind, exact_handle: bool, result: ObservationAction) -> bool {
    match result {
        ObservationAction::Exact => kind == ObservationKind::Found && exact_handle,
        ObservationAction::WrongHandle => kind == ObservationKind::Found && !exact_handle,
        ObservationAction::Empty => kind == ObservationKind::Empty,
        ObservationAction::OriginalError => kind == ObservationKind::OtherError || (kind == ObservationKind::Unsupported && no_list),
        ObservationAction::Unavailable => kind == ObservationKind::MissingPort && no_list,
        ObservationAction::Fleet => !no_list && (kind == ObservationKind::MissingPort || kind == ObservationKind::Unsupported),
    }
}
pub open spec fn runtime_observation_handle_rule(no_list: bool, requested: &str, observed: RuntimeObservationResult, result: ObservationAction) -> bool {
    match result {
        ObservationAction::Exact => match observed { RuntimeObservationResult::Found(handle) => requested@ == handle@, _ => false },
        ObservationAction::WrongHandle => match observed { RuntimeObservationResult::Found(handle) => requested@ != handle@, _ => false },
        ObservationAction::Empty => observed is Empty,
        ObservationAction::OriginalError => observed is OtherError || (observed is Unsupported && no_list),
        ObservationAction::Unavailable => observed is MissingPort && no_list,
        ObservationAction::Fleet => !no_list && (observed is MissingPort || observed is Unsupported),
    }
}
}

verus! {
pub open spec fn takeover_runtime_ready_rule(takeover: bool, hydration: Option<Result<(), ()>>, result: bool) -> bool {
    let successful = match hydration { Some(Ok(_)) => true, _ => false };
    result == (!takeover || successful)
}

pub open spec fn launch_options_rule(effort: Effort, autonomous: bool, own_credential: bool, result: LaunchOptions) -> bool {
    result.effort == effort && result.own_credential == own_credential
        && (result.permission == LaunchPermission::Autonomous <==> autonomous)
        && (result.permission == LaunchPermission::Guarded <==> !autonomous)
}

pub open spec fn capability_selection_rule(advertised: (bool,bool,bool,bool,bool,bool), result: Capabilities) -> bool {
    (if advertised.0 { result.conversation == Some(Capability::Conversation) } else { result.conversation.is_none() })
    && (if advertised.1 { result.snapshot == Some(Capability::Snapshot) } else { result.snapshot.is_none() })
    && (if advertised.2 { result.steer == Some(Capability::Steer) } else { result.steer.is_none() })
    && (if advertised.3 { result.interrupt == Some(Capability::Interrupt) } else { result.interrupt.is_none() })
    && (if advertised.4 { result.usage == Some(Capability::Usage) } else { result.usage.is_none() })
    && (if advertised.5 { result.resources == Some(Capability::Resources) } else { result.resources.is_none() })
}
pub open spec fn sandbox_spec_choices_rule(bound: bool, machine_image: bool, custom_image: bool, result: (bool,bool,bool)) -> bool {
    (result.0 <==> bound) && (result.1 <==> machine_image) && (result.2 <==> !custom_image)
}
pub open spec fn recovery_failure_rule(temporary: bool, history: bool, result: RecoveryFailure) -> bool {
    match result {
        RecoveryFailure::EvidenceUnavailable => temporary,
        RecoveryFailure::AuthorityChanged => !temporary && !history,
        RecoveryFailure::ProviderEvidenceRefused => !temporary && history,
    }
}
pub open spec fn reopening_retry_rule(disposition: RecoveryDisposition, result: bool) -> bool {
    result == (disposition == RecoveryDisposition::EvidenceUnavailable)
}
pub open spec fn startup_provider_failure_rule(kind: ProviderFailure, result: Option<StartupFailure>) -> bool {
    match result {
        Some(StartupFailure::Unavailable) => kind == ProviderFailure::Unavailable,
        Some(StartupFailure::IdentityRefused) => kind == ProviderFailure::Rejected || kind == ProviderFailure::IdentityConflict,
        Some(StartupFailure::AdmittedSandboxSpecDrift) => kind == ProviderFailure::SpecDrift,
        Some(StartupFailure::NativePoolConfigurationDrift) => kind == ProviderFailure::PoolDrift,
        Some(StartupFailure::NativePoolDefinitionAbsent) => kind == ProviderFailure::PoolAbsent,
        Some(StartupFailure::NativeHomeIdentity) => false,
        None => kind == ProviderFailure::Other,
    }
}
pub open spec fn startup_correlation_rule(recorded: &str, actual: &str, result: bool) -> bool {
    result == (recorded@ == actual@)
}
pub open spec fn agent_create_origin_rule(origin: AgentCreateOrigin, result: CreateOrigin) -> bool {
    (result is Lifecycle <==> origin is Lifecycle)
        && (result is ExistingWorkspace <==> origin is Manual)
}

pub open spec fn create_origin_rule(origin: CreateOrigin, lifecycle_class: &str, result: (&str,&str)) -> bool {
    match origin {
        CreateOrigin::Lifecycle => result.0@ == "lifecycle"@ && result.1@ == lifecycle_class@,
        CreateOrigin::ExistingWorkspace => result.0@ == "existing_workspace"@ && result.1@ == "unknown"@,
        CreateOrigin::Background => result.0@ == "background"@ && result.1@ == "unknown"@,
    }
}
pub open spec fn same_lifecycle_operation_rule(agent: Option<&str>, sandbox: Option<&str>, result: bool) -> bool {
    result == (agent.is_some() && sandbox.is_some() && agent.unwrap()@ == sandbox.unwrap()@)
}
}

verus! {
pub open spec fn endpoint_scheme_rule(value: &[u8], has_scheme: bool, result: EndpointScheme) -> bool {
    let refused = value@.len() == 0 || value@[0] == b'/';
    match result {
        EndpointScheme::Refuse => refused,
        EndpointScheme::Keep => !refused && has_scheme,
        EndpointScheme::AddHttps => !refused && !has_scheme,
    }
}
pub open spec fn json_media_rule(json: bool, parameter: ContentType, result: bool) -> bool {
    result == (json && (parameter == ContentType::NoParameter || parameter == ContentType::CharsetUtf8))
}
pub open spec fn title_response_headers_rule(count: usize, utf8_json: bool, encoding: bool, protected: bool,result: bool) -> bool {
    result == (count == 1 && utf8_json && !encoding && !protected)
}
pub open spec fn model_body_rule(bytes: usize, maximum: usize, protected: bool, result: bool) -> bool {
    result == (bytes <= maximum && !protected)
}
pub open spec fn title_output_kind_rule(kind: Option<&str>, message: bool, result: bool) -> bool {
    result == (kind.is_some() && ((message && kind.unwrap()@ == "message"@) || (!message && kind.unwrap()@ == "output_text"@)))
}
pub open spec fn title_piece_eligible(piece: TitleOutputPiece) -> bool {
    title_output_kind_rule(piece.parent, true, true)
        && title_output_kind_rule(piece.kind, false, true)
}

pub open spec fn title_response_text_rule(direct: Option<&str>, pieces: &[TitleOutputPiece], result: TitleTextSelection) -> bool {
    match result {
        TitleTextSelection::Direct(text) => direct.is_some() && direct.unwrap()@ == text@,
        TitleTextSelection::Piece(index) => direct.is_none() && index < pieces@.len()
            && title_piece_eligible(pieces@[index as int])
            && (forall|j: int| 0 <= j < index ==> !title_piece_eligible(#[trigger] pieces@[j])),
        TitleTextSelection::Missing => direct.is_none()
            && (forall|i: int| 0 <= i < pieces@.len() ==> !title_piece_eligible(#[trigger] pieces@[i])),
    }
}

pub open spec fn title_client_settings_rule(model: &str, timeout_nanos: u128, cap: usize, result: Option<&str>) -> bool {
    let usable = model@.len() > 0 && timeout_nanos != 0 && cap != 0;
    result.is_some() == usable && (usable ==> result.unwrap()@ == model@)
}

pub open spec fn title_connect_timeout_rule(request_nanos: u128, result: u64) -> bool {
    result as int <= request_nanos as int && result <= 3_000_000_000
        && (result as int == request_nanos as int || result == 3_000_000_000)
}

pub open spec fn title_request_model_rule(requested: &str, deployed: &str, result: bool) -> bool {
    result == (requested@.len() > 0 && requested@ == deployed@)
}

pub open spec fn title_dispatch_time_rule(remaining_nanos: Option<u128>, result: bool) -> bool {
    result == (remaining_nanos.is_some() && remaining_nanos.unwrap() > 0)
}

pub open spec fn suggestion_shape_rule(unknown_kind: bool, messages: usize, role: Option<&str>, contents: usize, kind: Option<&str>, text_bytes: Option<usize>, result: bool) -> bool {
    let assistant = role.is_some() && role.unwrap()@ == "assistant"@;
    let output_text = kind.is_some() && kind.unwrap()@ == "output_text"@;
    result == (!unknown_kind && messages == 1 && assistant && contents == 1 && output_text
        && text_bytes.is_some() && text_bytes.unwrap() <= 4096)
}
pub open spec fn suggestion_usage_rule(model: Option<usize>, currency: bool, amount: Option<usize>, amount_valid: bool, result: (bool,bool)) -> bool {
    (result.0 <==> model.is_some() && model.unwrap() <= 128)
        && (result.1 <==> currency && amount_valid && amount.is_some() && amount.unwrap() <= 32)
}
}

verus! {
pub open spec fn ascii_lower(byte: u8) -> u8 {
    if 65 <= byte <= 90 { (byte as int + 32) as u8 } else { byte }
}
pub open spec fn ascii_case_equal_rule(left: &[u8], right: &[u8], result: bool) -> bool {
    result == (left@.len() == right@.len() && forall|j: int| 0 <= j < left@.len() ==> ascii_lower(left@[j]) == ascii_lower(right@[j]))
}
pub open spec fn suggestion_item_kind_rule(kind: Option<&str>, result: bool) -> bool {
    result == (kind.is_some() && (kind.unwrap()@ == "message"@ || kind.unwrap()@ == "reasoning"@))
}
}

verus! {
pub open spec fn suggestion_headers_rule(ok: bool, media_type: Option<&str>, encoding: bool, protected: bool, result: bool) -> bool {
    result == (ok && media_type.is_some() && media_type.unwrap()@ == "application/json"@ && !encoding && !protected)
}
pub open spec fn runtime_home_read_result<T, E>(
    observed: &Option<Result<T, E>>, result: &Result<Option<T>, E>,
) -> bool {
    match observed {
        None => *result == Ok(None),
        Some(Ok(home)) => *result == Ok(Some(*home)),
        Some(Err(error)) => *result == Err(*error),
    }
}

}
