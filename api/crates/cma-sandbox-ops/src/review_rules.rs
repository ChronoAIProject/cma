//! Exact authority, recovery, and admission outcomes at operation boundaries.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("review_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundInspection {
    Ready,
    RuntimeRefused,
    MissingStatus,
    InvalidIdentity,
    Replaced,
}

// Rule — Refuse a different or nonrunning runtime first. An attached home needs exact live process proof, with replacement retryable and missing or invalid identity refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bound_inspection_rule(identity, running, home_required, process, result)))]
pub fn bound_inspection(
    identity: bool,
    running: bool,
    home_required: bool,
    process: Option<Result<bool, ()>>,
) -> BoundInspection {
    if !identity || !running {
        return BoundInspection::RuntimeRefused;
    }
    if !home_required {
        return BoundInspection::Ready;
    }
    match process {
        None => BoundInspection::MissingStatus,
        Some(Err(())) => BoundInspection::InvalidIdentity,
        Some(Ok(false)) => BoundInspection::Replaced,
        Some(Ok(true)) => BoundInspection::Ready,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryCheck {
    Ready,
    AuthorityChanged,
    UnsupportedImage,
    EvidenceUnavailable,
}

// Rule — Retained recovery requires exact live authority and supported image before status. Invalid status identity is authority change; absent or unready status is insufficient evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_check_rule(authority, image_supported, status, result)))]
pub fn retained_check(
    authority: bool,
    image_supported: bool,
    status: Option<(bool, bool)>,
) -> RecoveryCheck {
    if !authority {
        return RecoveryCheck::AuthorityChanged;
    }
    if !image_supported {
        return RecoveryCheck::UnsupportedImage;
    }
    match status {
        Some((false, _)) => RecoveryCheck::AuthorityChanged,
        Some((true, true)) => RecoveryCheck::Ready,
        _ => RecoveryCheck::EvidenceUnavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupAdmission {
    Proceed,
    Hold,
    Probe,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HoldState {
    Absent,
    Closed { decision: StartupAdmission },
    Resuming { ready: bool },
}

// Rule — Unheld work proceeds, closed work retains the exact qualified probe decision, and resuming work proceeds only after its delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_admission_rule(state, result)))]
pub fn startup_admission(state: HoldState) -> StartupAdmission {
    match state {
        HoldState::Absent | HoldState::Resuming { ready: true } => StartupAdmission::Proceed,
        HoldState::Resuming { ready: false } => StartupAdmission::Hold,
        HoldState::Closed { decision } => decision,
    }
}

// Rule — Closed holds retain an outstanding permit or fresh observation. Resuming entries expire only at their separate resume-window boundary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keep_hold_entry_rule(resuming, permit, fresh_closed, fresh_resume, result)))]
pub fn keep_hold_entry(
    resuming: bool,
    permit: bool,
    fresh_closed: bool,
    fresh_resume: bool,
) -> bool {
    if resuming {
        fresh_resume
    } else {
        permit || fresh_closed
    }
}

// Rule — Only the exact three provider quota and inactive-billing codes make a quota refusal permanent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permanent_quota_code_rule(code, result)))]
pub fn permanent_quota_code(code: &str) -> bool {
    code == "insufficient_quota"
        || code == "billing_hard_limit_reached"
        || code == "billing_not_active"
}

// Rule — A durable recovery reservation takes precedence; the legacy unpublished allocation may use the recorded high-water mark only when that reservation is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reserved_generation_rule(reserved, legacy, high_water, result)))]
pub fn reserved_generation(reserved: Option<u64>, legacy: bool, high_water: u64) -> Option<u64> {
    match reserved {
        Some(generation) => Some(generation),
        None if legacy => Some(high_water),
        None => None,
    }
}

// Rule — Admit the reserved recovery candidate only if its reconstructed specification and admitted update target both match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reserved_drift_rule(spec_matches, image_matches, result)))]
pub fn reserved_drift(spec_matches: bool, image_matches: bool) -> bool {
    spec_matches && image_matches
}

// Rule — Unpublished recovery may replace the prior generation only using the exact retained suspended binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unpublished_generation_rule(base, source, exact_binding, result)))]
pub fn unpublished_generation(base: u64, source: Option<u64>, exact_binding: bool) -> Option<u64> {
    match source {
        None => Some(base),
        Some(generation) if exact_binding => Some(generation),
        Some(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Hydration<'a> {
    Skip,
    MissingBoot,
    Hydrate(Option<&'a str>),
}

// Rule — Non-native handles need no hydration; native verification requires the original recorded boot when requested.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hydration_decision_rule(native, verify_boot, boot, result)))]
pub fn hydration_decision<'a>(
    native: bool,
    verify_boot: bool,
    boot: Option<&'a str>,
) -> Hydration<'a> {
    if !native {
        Hydration::Skip
    } else if !verify_boot {
        Hydration::Hydrate(None)
    } else {
        match boot {
            Some(boot) => Hydration::Hydrate(Some(boot)),
            None => Hydration::MissingBoot,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservationKind {
    Found,
    Empty,
    Unsupported,
    OtherError,
    MissingPort,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservationAction {
    Exact,
    Empty,
    WrongHandle,
    OriginalError,
    Unavailable,
    Fleet,
}

// Rule — Preserve exact observations and errors. Fallback to a fleet list is allowed only for a missing or unsupported observation port when the caller permits listing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_action_rule(no_list, kind, exact_handle, result)))]
pub fn observation_action(
    no_list: bool,
    kind: ObservationKind,
    exact_handle: bool,
) -> ObservationAction {
    match kind {
        ObservationKind::Found if exact_handle => ObservationAction::Exact,
        ObservationKind::Found => ObservationAction::WrongHandle,
        ObservationKind::Empty => ObservationAction::Empty,
        ObservationKind::MissingPort if no_list => ObservationAction::Unavailable,
        ObservationKind::Unsupported if no_list => ObservationAction::OriginalError,
        ObservationKind::OtherError => ObservationAction::OriginalError,
        ObservationKind::MissingPort | ObservationKind::Unsupported => ObservationAction::Fleet,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RuntimeObservationResult<'a> {
    Found(&'a str),
    Empty,
    Unsupported,
    OtherError,
    MissingPort,
}

// Rule — A found runtime uses exact handle equality. Preserve original observation errors and allow fleet fallback only when the port is missing or unsupported and listing is permitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_observation_handle_rule(no_list, requested, observed, result)))]
pub fn runtime_observation_handle(
    no_list: bool,
    requested: &str,
    observed: RuntimeObservationResult<'_>,
) -> ObservationAction {
    let (kind, exact) = match observed {
        RuntimeObservationResult::Found(actual) => (ObservationKind::Found, requested == actual),
        RuntimeObservationResult::Empty => (ObservationKind::Empty, false),
        RuntimeObservationResult::Unsupported => (ObservationKind::Unsupported, false),
        RuntimeObservationResult::OtherError => (ObservationKind::OtherError, false),
        RuntimeObservationResult::MissingPort => (ObservationKind::MissingPort, false),
    };
    observation_action(no_list, kind, exact)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchPermission {
    Guarded,
    Autonomous,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchOptions {
    pub effort: Effort,
    pub permission: LaunchPermission,
    pub own_credential: bool,
}

// Rule — A qualified direct Open handle is usable on takeover only after hydration succeeds.
#[expect(clippy::match_like_matches_macro, reason = "Keep the proved outcome branches explicit")]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures takeover_runtime_ready_rule(takeover, hydration, result)))]
pub fn takeover_runtime_ready(takeover: bool, hydration: Option<Result<(), ()>>) -> bool {
    match (takeover, hydration) {
        (false, _) | (true, Some(Ok(_))) => true,
        _ => false,
    }
}

// Rule — Preserve the profile's exact reasoning effort and credential model; only an explicitly autonomous profile receives autonomous execution permission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_options_rule(effort, autonomous, own_credential, result)))]
pub fn launch_options(effort: Effort, autonomous: bool, own_credential: bool) -> LaunchOptions {
    LaunchOptions {
        effort,
        permission: if autonomous {
            LaunchPermission::Autonomous
        } else {
            LaunchPermission::Guarded
        },
        own_credential,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    Conversation,
    Snapshot,
    Steer,
    Interrupt,
    Usage,
    Resources,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub conversation: Option<Capability>,
    pub snapshot: Option<Capability>,
    pub steer: Option<Capability>,
    pub interrupt: Option<Capability>,
    pub usage: Option<Capability>,
    pub resources: Option<Capability>,
}

// Rule — Each advertised capability grants precisely the corresponding ability in its fixed slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capability_selection_rule(advertised, result)))]
pub fn capability_selection(advertised: (bool, bool, bool, bool, bool, bool)) -> Capabilities {
    Capabilities {
        conversation: if advertised.0 {
            Some(Capability::Conversation)
        } else {
            None
        },
        snapshot: if advertised.1 {
            Some(Capability::Snapshot)
        } else {
            None
        },
        steer: if advertised.2 {
            Some(Capability::Steer)
        } else {
            None
        },
        interrupt: if advertised.3 {
            Some(Capability::Interrupt)
        } else {
            None
        },
        usage: if advertised.4 {
            Some(Capability::Usage)
        } else {
            None
        },
        resources: if advertised.5 {
            Some(Capability::Resources)
        } else {
            None
        },
    }
}

// Rule — A bound runtime uses its own recorded credential reaches; machine inclusion requires the admitted machine image, and the native pool image applies only when no custom image was selected.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_spec_choices_rule(bound, machine_image, custom_image, result)))]
pub fn sandbox_spec_choices(
    bound: bool,
    machine_image: bool,
    custom_image: bool,
) -> (bool, bool, bool) {
    (bound, machine_image, !custom_image)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryFailure {
    EvidenceUnavailable,
    AuthorityChanged,
    ProviderEvidenceRefused,
}

// Rule — Temporary adapter unavailability cannot certify recovery; a permanent refusal becomes authority change, or a provider-history refusal during history verification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_failure_rule(temporary, history, result)))]
pub fn recovery_failure(temporary: bool, history: bool) -> RecoveryFailure {
    if temporary {
        RecoveryFailure::EvidenceUnavailable
    } else if history {
        RecoveryFailure::ProviderEvidenceRefused
    } else {
        RecoveryFailure::AuthorityChanged
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryDisposition {
    ActiveLifecycle,
    RecordedBootPresent,
    ExactBootReplacement,
    ExactSuspendedRuntime,
    EvidenceUnavailable,
    AuthorityChanged,
    TerminalFailure,
    ChildActivity,
    UnsupportedImageAuthority,
    ProviderEvidenceRefused,
    IncompleteHistory,
}

// Rule — Reopening retries only the unavailable-evidence disposition. Every other retained recovery refusal is final for this attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reopening_retry_rule(disposition, result)))]
pub fn reopening_retry(disposition: RecoveryDisposition) -> bool {
    matches!(disposition, RecoveryDisposition::EvidenceUnavailable)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupFailure {
    Unavailable,
    IdentityRefused,
    NativeHomeIdentity,
    AdmittedSandboxSpecDrift,
    NativePoolConfigurationDrift,
    NativePoolDefinitionAbsent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderFailure {
    Unavailable,
    Rejected,
    IdentityConflict,
    SpecDrift,
    PoolDrift,
    PoolAbsent,
    Other,
}

// Rule — Startup records only the six recognized provider error kinds, with rejection and operation identity conflict sharing the same exact refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_provider_failure_rule(kind, result)))]
pub fn startup_provider_failure(kind: ProviderFailure) -> Option<StartupFailure> {
    match kind {
        ProviderFailure::Unavailable => Some(StartupFailure::Unavailable),
        ProviderFailure::Rejected | ProviderFailure::IdentityConflict => {
            Some(StartupFailure::IdentityRefused)
        }
        ProviderFailure::SpecDrift => Some(StartupFailure::AdmittedSandboxSpecDrift),
        ProviderFailure::PoolDrift => Some(StartupFailure::NativePoolConfigurationDrift),
        ProviderFailure::PoolAbsent => Some(StartupFailure::NativePoolDefinitionAbsent),
        ProviderFailure::Other => None,
    }
}

// Rule — Attempt-scoped diagnostic data may classify only exactly the unavailable error text recorded by that same attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures startup_correlation_rule(recorded, actual, result)))]
pub fn startup_correlation(recorded: &str, actual: &str) -> bool {
    recorded == actual
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateOrigin {
    Lifecycle,
    ExistingWorkspace,
    Background,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentCreateOrigin {
    Lifecycle,
    Manual,
    Trigger,
    WorkspaceProfile,
}

// Rule — A lifecycle admission reports Lifecycle, a Manual Agent reports ExistingWorkspace, and a Trigger or WorkspaceProfile Agent reports Background.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_create_origin_rule(origin, result)))]
pub fn classify_agent_create_origin(origin: AgentCreateOrigin) -> CreateOrigin {
    match origin {
        AgentCreateOrigin::Lifecycle => CreateOrigin::Lifecycle,
        AgentCreateOrigin::Manual => CreateOrigin::ExistingWorkspace,
        AgentCreateOrigin::Trigger | AgentCreateOrigin::WorkspaceProfile => CreateOrigin::Background,
    }
}

// Rule — Only a lifecycle operation carries the admitted lifecycle create class; every other origin reports unknown class with its own fixed path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_origin_rule(origin, lifecycle_class, result)))]
pub fn create_origin(
    origin: CreateOrigin,
    lifecycle_class: &'static str,
) -> (&'static str, &'static str) {
    match origin {
        CreateOrigin::Lifecycle => ("lifecycle", lifecycle_class),
        CreateOrigin::ExistingWorkspace => ("existing_workspace", "unknown"),
        CreateOrigin::Background => ("background", "unknown"),
    }
}

// Rule — Warm lifecycle completion requires the exact same operation on both the Agent and Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_lifecycle_operation_rule(agent, sandbox, result)))]
pub fn same_lifecycle_operation(agent: Option<&str>, sandbox: Option<&str>) -> bool {
    match (agent, sandbox) {
        (Some(agent), Some(sandbox)) => agent == sandbox,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointScheme {
    Refuse,
    Keep,
    AddHttps,
}

// Rule — Endpoint normalization refuses the empty value and absolute-path syntax; a supplied scheme is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures endpoint_scheme_rule(value, has_scheme, result)))]
pub fn endpoint_scheme(value: &[u8], has_scheme: bool) -> EndpointScheme {
    if value.is_empty() || value[0] == b'/' {
        EndpointScheme::Refuse
    } else if has_scheme {
        EndpointScheme::Keep
    } else {
        EndpointScheme::AddHttps
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentType {
    NoParameter,
    CharsetUtf8,
    OtherParameter,
}

// Rule — An application/json response permits no parameter or the one supported UTF-8 charset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures json_media_rule(json, parameter, result)))]
pub fn json_media(json: bool, parameter: ContentType) -> bool {
    json && !matches!(parameter, ContentType::OtherParameter)
}

// Rule — A title response must carry one UTF-8 JSON content type and no content encoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_response_headers_rule(count, utf8_json, encoding, protected, result)))]
pub fn title_response_headers(
    count: usize,
    utf8_json: bool,
    encoding: bool,
    protected: bool,
) -> bool {
    count == 1 && utf8_json && !encoding && !protected
}

// Rule — Protected request or response bytes are refused and a request exactly at its byte cap is allowed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures model_body_rule(bytes, maximum, protected, result)))]
pub fn model_body(bytes: usize, maximum: usize, protected: bool) -> bool {
    bytes <= maximum && !protected
}

// Rule — The title parser selects the first message's first typed output-text item according to traversal order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_output_kind_rule(kind, message, result)))]
pub fn title_output_kind(kind: Option<&str>, message: bool) -> bool {
    if message {
        kind == Some("message")
    } else {
        kind == Some("output_text")
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TitleOutputPiece<'a> {
    pub parent: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub text: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TitleTextSelection<'a> {
    Direct(&'a str),
    Piece(usize),
    Missing,
}

// Rule — Direct text wins. Otherwise use the first output_text in a message, including a piece whose text is malformed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_response_text_rule(direct, pieces, result)))]
pub fn title_response_text<'a>(
    direct: Option<&'a str>,
    pieces: &[TitleOutputPiece<'a>],
) -> TitleTextSelection<'a> {
    if let Some(text) = direct {
        return TitleTextSelection::Direct(text);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            direct.is_none(),
            0 <= index <= pieces.len(),
            forall|i: int| 0 <= i < index ==> !title_piece_eligible(#[trigger] pieces@[i]),
        decreases pieces.len() - index,
    ))]
    while index < pieces.len() {
        let piece = &pieces[index];
        if title_output_kind(piece.parent, true) && title_output_kind(piece.kind, false) {
            return TitleTextSelection::Piece(index);
        }
        index += 1;
    }
    TitleTextSelection::Missing
}

// Rule — Build a title client only with a nonempty trimmed model, positive timeout, and positive response bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_client_settings_rule(model, timeout_nanos, cap, result)))]
pub fn title_client_settings(model: &str, timeout_nanos: u128, cap: usize) -> Option<&str> {
    if !model.is_empty() && timeout_nanos > 0 && cap > 0 {
        Some(model)
    } else {
        None
    }
}

// Rule — The title connection shares the request deadline up to a three-second connect cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_connect_timeout_rule(request_nanos, result)))]
pub fn title_connect_timeout_nanos(request_nanos: u128) -> u64 {
    request_nanos.min(3_000_000_000) as u64
}

// Rule — Freeze a title request only when its trimmed model is nonempty and equals the deployment model.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_request_model_rule(requested, deployed, result)))]
pub fn title_request_model(requested: &str, deployed: &str) -> bool {
    !requested.is_empty() && requested == deployed
}

// Rule — A frozen title request can be sent only while its sampled deadline has positive remaining time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_dispatch_time_rule(remaining_nanos, result)))]
pub fn title_dispatch_time(remaining_nanos: Option<u128>) -> bool {
    match remaining_nanos {
        Some(nanos) => nanos > 0,
        None => false,
    }
}

// Rule — Suggestion output permits only reasoning and message items, with exactly one assistant message and exactly one bounded output text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_shape_rule(unknown_kind, messages, role, contents, kind, text_bytes, result)))]
pub fn suggestion_shape(
    unknown_kind: bool,
    messages: usize,
    role: Option<&str>,
    contents: usize,
    kind: Option<&str>,
    text_bytes: Option<usize>,
) -> bool {
    !unknown_kind
        && messages == 1
        && role == Some("assistant")
        && contents == 1
        && kind == Some("output_text")
        && match text_bytes {
            Some(bytes) => bytes <= 4096,
            None => false,
        }
}

// Rule — Optional usage values are retained only when the model fits and the USD amount is bounded, finite and nonnegative.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_usage_rule(model, currency, amount, amount_valid, result)))]
pub fn suggestion_usage(
    model: Option<usize>,
    currency: bool,
    amount: Option<usize>,
    amount_valid: bool,
) -> (bool, bool) {
    let model_valid = match model {
        Some(bytes) => bytes <= 128,
        None => false,
    };
    let cost_valid = match amount {
        Some(bytes) => currency && bytes <= 32 && amount_valid,
        None => false,
    };
    (model_valid, cost_valid)
}

// Rule — Case-insensitive media tokens have equal byte lengths and the same ASCII-folded byte at every position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ascii_case_equal_rule(left, right, result)))]
#[allow(clippy::manual_range_contains, clippy::manual_is_ascii_check)]
pub fn ascii_case_equal(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        left.len() == right.len(),
        0 <= index <= left.len(),
        forall|j: int| 0 <= j < index ==> ascii_lower(left@[j]) == ascii_lower(right@[j]),
        decreases left.len() - index,
    ))]
    while index < left.len() {
        let left_byte = left[index];
        let right_byte = right[index];
        let left_folded = if b'A' <= left_byte && left_byte <= b'Z' {
            left_byte + 32
        } else {
            left_byte
        };
        let right_folded = if b'A' <= right_byte && right_byte <= b'Z' {
            right_byte + 32
        } else {
            right_byte
        };
        if left_folded != right_folded {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A suggestion output array may contain only message and reasoning items.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_item_kind_rule(kind, result)))]
pub fn suggestion_item_kind(kind: Option<&str>) -> bool {
    kind == Some("message") || kind == Some("reasoning")
}

// Rule — A suggestion response requires success status, exact application/json media type, no content encoding and no protected header data.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures suggestion_headers_rule(ok, media_type, encoding, protected, result)))]
pub fn suggestion_headers(
    ok: bool,
    media_type: Option<&str>,
    encoding: bool,
    protected: bool,
) -> bool {
    ok && media_type == Some("application/json") && !encoding && !protected
}

// Rule — A missing attachment has no identity. A present attachment's decode result is authoritative.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_home_read_result(&observed, &result)))]
pub fn read_runtime_home<T, E>(observed: Option<Result<T, E>>) -> Result<Option<T>, E> {
    match observed {
        None => Ok(None),
        Some(Ok(home)) => Ok(Some(home)),
        Some(Err(error)) => Err(error),
    }
}
