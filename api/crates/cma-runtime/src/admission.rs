//! Admission and identity checks for retained runtime authority.

use crate::decisions::valid_origin_fence;
use crate::enforcement::{exact_bytes, lower_hex};

#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

/// A named GitHub route is selected by slug. A bare route uses either service identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_route_rule(selector@, named, catalog@, service@, result)))]
pub fn github_route_matches(selector: &[u8], named: bool, catalog: &[u8], service: &[u8]) -> bool {
    if named {
        exact_bytes(selector, b"api-github")
    } else {
        exact_bytes(selector, catalog) || exact_bytes(selector, service)
    }
}

/// Scoped ledger identities use a bounded nonempty string without Unicode control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_scope_id_rule(id.spec_bytes(), result)))]
pub fn mutation_scope_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 256 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == id.spec_bytes(), 1 <= bytes@.len() <= 256, index <= bytes@.len(),
            forall|i: int| 0 <= i < index ==> !#[trigger] scope_control_at(bytes@, i),
        decreases bytes@.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        // Unicode controls are the ASCII C0 and DEL bytes and UTF-8 C1 pairs.
        if byte <= 31
            || byte == 127
            || (byte == 0xc2 && index + 1 < bytes.len() && matches!(bytes[index + 1], 0x80..=0x9f))
        {
            #[cfg(verus_keep_ghost)]
            proof! { assert(scope_control_at(bytes@, index as int)); }
            return false;
        }
        index += 1;
    }
    true
}

/// Validate the envelope before looking up any ledger receipt or fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_envelope_rule(origin, accepted, operation@, action_length, result)))]
pub fn mutation_envelope(
    origin: u64,
    accepted: u64,
    operation: &[u8],
    action_length: usize,
) -> bool {
    valid_origin_fence(origin, accepted)
        && lower_hex(operation, 64)
        && action_length > 0
        && action_length <= 64
}

/// How an admitted mutation affects its descendants.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Descendants {
    Preserve,
    Invalidate,
    ActivateOnSuccess,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Descendants {
    /// Stable discriminant stored in mutation receipts.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures descendants_code_rule(self, result)))]
    pub fn value(self) -> i64 {
        match self {
            Self::Preserve => 0,
            Self::Invalidate => 1,
            Self::ActivateOnSuccess => 2,
        }
    }
}

/// Only subtree-changing Workspace mutations check the latest admission.
/// Invalidation also requires the subtree to be closed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_admission_rule(workspace, descendants, result)))]
pub fn workspace_admission(workspace: bool, descendants: Descendants) -> Option<bool> {
    match (workspace, descendants) {
        (true, Descendants::Invalidate) => Some(true),
        (true, Descendants::ActivateOnSuccess) => Some(false),
        _ => None,
    }
}

/// Validate the disk binding against the configured version and identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_binding_rule(disk, expected, generation, restore, result)))]
pub fn home_binding_valid(
    disk: (u8, &[u8], &[u8]),
    expected: (u8, &[u8], &[u8]),
    generation: u64,
    restore: Option<&[u8]>,
) -> bool {
    disk.0 == expected.0
        && exact_bytes(disk.1, expected.1)
        && exact_bytes(disk.2, expected.2)
        && generation != 0
        && match restore {
            Some(digest) => lower_hex(digest, 64),
            None => true,
        }
}

/// Confirm that the persisted record belongs to this runtime and uses its current format.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_record_identity_rule(disk, expected, result)))]
pub fn install_record_identity(disk: (u8, &[u8]), expected: (u8, &[u8])) -> bool {
    disk.0 == expected.0 && exact_bytes(disk.1, expected.1)
}

/// The install receipt binds the exact request and accounts for every command.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_receipt_identity_rule(disk, expected, result)))]
pub fn install_receipt_identity(
    disk: (&[u8], &[u8], usize),
    expected: (&[u8], &[u8], usize),
) -> bool {
    exact_bytes(disk.0, expected.0) && exact_bytes(disk.1, expected.1) && disk.2 == expected.2
}

/// A zero fence cannot start an admission lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_fence_present_rule(accepted, result)))]
pub fn admission_fence_present(accepted: u64) -> bool {
    accepted != 0
}

/// The scoped fence takes priority over any historical fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_fence_rule(accepted, scoped, historical, result)))]
pub fn admission_fence_refusal(accepted: u64, scoped: u64, historical: Option<u64>) -> Option<u64> {
    if let Some(refusal) = crate::decisions::stale_fence(accepted, scoped) {
        return Some(refusal);
    }
    match historical {
        Some(fence) => crate::decisions::stale_fence(accepted, fence),
        None => None,
    }
}

/// Project the native scope without moving serialized keys into the proof.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgerScope<'a> {
    Sandbox,
    Workspace,
    Credential,
    AgentSlot(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ParentRead<'a> {
    Sandbox,
    Workspace(&'a str),
    Superseded,
    Ready(i64, i64),
}

/// An outer None requests a read. An absent row after a read contributes zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_barriers_rule(scope, top, workspace, result)))]
pub fn parent_barriers<'a>(
    scope: LedgerScope<'a>,
    top: Option<Option<(i64, bool)>>,
    workspace: Option<Option<(i64, bool)>>,
) -> ParentRead<'a> {
    if matches!(scope, LedgerScope::Sandbox) {
        return ParentRead::Ready(0, 0);
    }
    let sandbox = match top {
        None => return ParentRead::Sandbox,
        Some(Some((_, true))) => return ParentRead::Superseded,
        Some(Some((rank, false))) => rank,
        Some(None) => 0,
    };
    if let LedgerScope::AgentSlot(key) = scope {
        match workspace {
            None => ParentRead::Workspace(key),
            Some(Some((_, true))) => ParentRead::Superseded,
            Some(Some((rank, false))) => ParentRead::Ready(sandbox, rank),
            Some(None) => ParentRead::Ready(sandbox, 0),
        }
    } else {
        ParentRead::Ready(sandbox, 0)
    }
}

/// The eviction horizon applies only to missing receipts. Replays retain their ranks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_admission_rule(fresh, origin, watermark, descendants, result)))]
pub fn receipt_admission(
    fresh: bool,
    origin: u64,
    watermark: Option<u64>,
    descendants: Descendants,
) -> Option<(i64, i64)> {
    if !fresh {
        return Some((0, 0));
    }
    if let Some(limit) = watermark {
        if origin <= limit {
            return None;
        }
    }
    if matches!(descendants, Descendants::Invalidate) {
        Some((1, 1))
    } else {
        Some((1, 0))
    }
}

/// The durable record, an exclusive create result or a completed execution.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallEvent {
    Absent,
    Existing,
    Admission(bool),
    Replay(InstallPhase, bool),
    Execution(Result<(), bool>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallPhase {
    Started,
    Completed,
    Failed,
    Indeterminate,
    Inherited,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallAction {
    TryCreate,
    Replay,
    Execute,
    ModeConflict,
    Mismatch,
    InProgress,
    ReturnReceipt,
    ReturnFailure,
    Unknown,
    WriteCompleted,
    WriteIndeterminate,
    WriteFailed,
}

/// Only winning admission can run commands. An uncertain effect cannot become a recorded failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_dispatch_rule(event, result)))]
pub fn install_dispatch(event: InstallEvent) -> InstallAction {
    use InstallAction::*;
    match event {
        InstallEvent::Absent => TryCreate,
        InstallEvent::Existing | InstallEvent::Admission(false) => Replay,
        InstallEvent::Admission(true) => Execute,
        InstallEvent::Replay(InstallPhase::Inherited, _) => ModeConflict,
        InstallEvent::Replay(_, false) => Mismatch,
        InstallEvent::Replay(InstallPhase::Started, true) => InProgress,
        InstallEvent::Replay(InstallPhase::Completed, true) => ReturnReceipt,
        InstallEvent::Replay(InstallPhase::Failed, true) => ReturnFailure,
        InstallEvent::Replay(InstallPhase::Indeterminate, true) => Unknown,
        InstallEvent::Execution(Ok(())) => WriteCompleted,
        InstallEvent::Execution(Err(true)) => WriteIndeterminate,
        InstallEvent::Execution(Err(false)) => WriteFailed,
    }
}

/// A tag names the evidence needed after checking the stored version and sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallCorruption {
    Identity,
    Request,
    Receipt,
    Failure,
    Inherited,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_record_rule(identity, phase, request, receipt, failure, result)))]
pub fn install_record_refusal(
    identity: bool,
    phase: InstallPhase,
    request: bool,
    receipt: bool,
    failure: bool,
) -> Option<InstallCorruption> {
    if !identity {
        return Some(InstallCorruption::Identity);
    }
    match phase {
        InstallPhase::Inherited if !receipt => Some(InstallCorruption::Inherited),
        InstallPhase::Failed if !request || !failure => Some(InstallCorruption::Failure),
        InstallPhase::Completed if !request || !receipt => Some(InstallCorruption::Receipt),
        InstallPhase::Started if !request => Some(InstallCorruption::Request),
        InstallPhase::Indeterminate if !request => Some(InstallCorruption::Request),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COMMAND_SECONDS: u64 = 600;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const TOTAL_COMMAND_SECONDS: u64 = 1_800;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_OUTPUT_BYTES: u32 = 32 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitRefusal {
    Timeout,
    Total,
    Output,
}

/// Enforce the original refusal order before constructing OS durations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_limits_rule(timeout, total, output, result)))]
pub fn command_limits(timeout: u64, total: u64, output: u32) -> Option<LimitRefusal> {
    if timeout == 0 || timeout > MAX_COMMAND_SECONDS {
        Some(LimitRefusal::Timeout)
    } else if total < timeout || total > TOTAL_COMMAND_SECONDS {
        Some(LimitRefusal::Total)
    } else if output == 0 || output > MAX_OUTPUT_BYTES {
        Some(LimitRefusal::Output)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallInput {
    Operation,
    Digest,
    CheckBounds,
}

/// The digest is compared only after an admissible operation identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_input_rule(length, blank, control, digest, result)))]
pub fn install_input(length: usize, blank: bool, control: bool, digest: bool) -> InstallInput {
    if blank || length > 256 || control {
        InstallInput::Operation
    } else if !digest {
        InstallInput::Digest
    } else {
        InstallInput::CheckBounds
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COMMANDS: usize = 64;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COMMAND_BYTES: usize = 16 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandRefusal {
    TooMany,
    At(usize),
}

/// Return the first invalid entry, after the batch limit takes precedence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_batch_rule(commands@, result)))]
pub fn command_batch(commands: &[&[u8]]) -> Option<CommandRefusal> {
    if commands.len() > MAX_COMMANDS {
        return Some(CommandRefusal::TooMany);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= commands@.len() <= MAX_COMMANDS,
            forall|i: int| 0 <= i < index ==> command_bytes_valid(#[trigger] commands@[i]@),
        decreases commands@.len() - index,
    ))]
    while index < commands.len() {
        let command = commands[index];
        if command.is_empty() || command.len() > MAX_COMMAND_BYTES {
            return Some(CommandRefusal::At(index));
        }
        let mut offset = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant 1 <= command@.len() <= MAX_COMMAND_BYTES,
                command == commands@[index as int],
                index < commands@.len() <= MAX_COMMANDS,
                forall|i: int| 0 <= i < index ==> command_bytes_valid(#[trigger] commands@[i]@),
                offset <= command@.len(),
                forall|i: int| 0 <= i < offset ==> #[trigger] command@[i] != 0,
            decreases command@.len() - offset,
        ))]
        while offset < command.len() {
            if command[offset] == 0 {
                return Some(CommandRefusal::At(index));
            }
            offset += 1;
        }
        index += 1;
    }
    None
}

/// Byte fields from a durable operation, without serialization or hashing.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum JournalKey<'a> {
    Mutation(&'a [u8], &'a [u8], &'a [u8]),
    Workspace(&'a [u8], &'a [u8], &'a [u8], &'a [u8], &'a [u8]),
    Request(&'a [u8], &'a [u8], &'a [u8]),
}

/// Matching an id never permits replay when the bound subject or JSON payload differs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_replay_rule(retained, requested, same_payload, result)))]
pub fn journal_replay(retained: JournalKey, requested: JournalKey, same_payload: bool) -> bool {
    if !same_payload {
        return false;
    }
    match (retained, requested) {
        (
            JournalKey::Mutation(id, request, payload),
            JournalKey::Mutation(op, digest, rendered),
        ) => exact_bytes(id, op) && exact_bytes(request, digest) && exact_bytes(payload, rendered),
        (
            JournalKey::Workspace(id, request, workspace, sandbox, kind),
            JournalKey::Workspace(op, digest, target, owner, action),
        ) => {
            exact_bytes(id, op)
                && exact_bytes(request, digest)
                && exact_bytes(workspace, target)
                && exact_bytes(sandbox, owner)
                && exact_bytes(kind, action)
        }
        (JournalKey::Request(id, request, workspace), JournalKey::Request(op, digest, target)) => {
            exact_bytes(id, op) && exact_bytes(request, digest) && exact_bytes(workspace, target)
        }
        _ => false,
    }
}

/// Digest agreement cannot substitute for the operation named by the worktree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_identity_rule(digest, operation@, expected@, result)))]
pub fn worktree_identity(digest: bool, operation: &[u8], expected: &[u8]) -> bool {
    digest && operation.len() <= 256 && exact_bytes(operation, expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalStatus {
    Started,
    Completed,
    Failed,
    Indeterminate,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalShape {
    Valid,
    MissingFailure,
    ValidateFailure,
    ValidateIndeterminate,
    Invalid,
}

/// Select the domain-specific failure validator only on a terminal record with no receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_shape_rule(status, receipt, failure, result)))]
pub fn journal_shape(status: JournalStatus, receipt: bool, failure: bool) -> JournalShape {
    match status {
        JournalStatus::Started if !receipt && !failure => JournalShape::Valid,
        JournalStatus::Completed if receipt && !failure => JournalShape::Valid,
        JournalStatus::Failed if !receipt && !failure => JournalShape::MissingFailure,
        JournalStatus::Indeterminate if !receipt && !failure => JournalShape::MissingFailure,
        JournalStatus::Failed if !receipt => JournalShape::ValidateFailure,
        JournalStatus::Indeterminate if !receipt => JournalShape::ValidateIndeterminate,
        _ => JournalShape::Invalid,
    }
}

/// Return whether the recorded error can be used unchanged for a terminal outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_failure_rule(code@, detail, retryable, expected, result)))]
pub fn journal_failure(
    code: &[u8],
    detail: &str,
    retryable: bool,
    expected: Option<&[u8]>,
) -> bool {
    crate::enforcement::terminal_install_failure(code, detail, retryable)
        && match expected {
            Some(bound) => exact_bytes(code, bound),
            None => true,
        }
}

/// Credential setup shares the setup path only. Normal identifiers retain the admitted kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_identity_rule(
    workspace@, kind@, operation@, expected@, credentials@, digest@, result
)))]
pub fn workspace_identity(
    workspace: &[u8],
    kind: &[u8],
    operation: &[u8],
    expected: &[u8],
    credentials: &[u8],
    digest: &[u8],
) -> bool {
    if workspace.is_empty() || workspace.len() > 128 || !lower_hex(digest, 64) {
        return false;
    }
    let primary = exact_bytes(operation, expected);
    let credential_setup = exact_bytes(kind, b"setup") && exact_bytes(operation, credentials);
    if !(primary || credential_setup) {
        return false;
    }
    let mut pos = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= workspace@.len() <= 128,
            pos <= workspace@.len(),
            lowercase_hex(digest@, 64),
            same_bytes(operation@, expected@) || (same_bytes(kind@, b"setup"@) && same_bytes(operation@, credentials@)),
            forall|j: int| 0 <= j < pos ==> workspace_id_byte(#[trigger] workspace@[j]),
        decreases workspace@.len() - pos,
    ))]
    while pos < workspace.len() {
        if !matches!(workspace[pos], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_') {
            return false;
        }
        pos += 1;
    }
    true
}

/// Identify the operation before reading or writing an indeterminate error.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalOperation {
    AgentOpen,
    AgentClose,
    RuntimeMutation,
    WorkspacePrepare,
    WorkspaceSetup,
    WorkspaceRemove,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_code_rule(operation, result)))]
pub fn indeterminate_journal_code(operation: JournalOperation) -> &'static str {
    match operation {
        JournalOperation::AgentOpen => "agent_open_outcome_unknown",
        JournalOperation::AgentClose => "agent_close_outcome_unknown",
        JournalOperation::RuntimeMutation => "runtime_mutation_outcome_unknown",
        JournalOperation::WorkspacePrepare => "workspace_prepare_outcome_unknown",
        JournalOperation::WorkspaceSetup => "workspace_setup_outcome_unknown",
        JournalOperation::WorkspaceRemove => "workspace_remove_outcome_unknown",
    }
}

/// Skill installations may carry different non-execution fields across replays.
/// All other subjects keep the wire type's exact structural equality.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_subject_rule(projected, left, right, result)))]
pub fn journal_subject(
    projected: bool,
    left: Option<(&[u8], bool)>,
    right: Option<(&[u8], bool)>,
) -> bool {
    match (left, right) {
        (Some((before, true)), Some((after, true))) => exact_bytes(before, after),
        (None, None) => projected,
        _ => false,
    }
}

/// The same validated ticket is returned to the pending or terminal consumer.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum JournalOutcome<T> {
    Resume(T),
    ReturnReceipt(T),
    ReturnFailure(T),
    ReturnIndeterminate(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_outcome_rule(status, ticket, result)))]
pub fn journal_outcome<T>(status: JournalStatus, ticket: T) -> JournalOutcome<T> {
    match status {
        JournalStatus::Started => JournalOutcome::Resume(ticket),
        JournalStatus::Completed => JournalOutcome::ReturnReceipt(ticket),
        JournalStatus::Failed => JournalOutcome::ReturnFailure(ticket),
        JournalStatus::Indeterminate => JournalOutcome::ReturnIndeterminate(ticket),
    }
}

/// Only the three canonical, case-sensitive wire tags name a Workspace error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_operation_rule(kind@, result)))]
pub fn workspace_operation(kind: &[u8]) -> Option<JournalOperation> {
    if exact_bytes(kind, b"prepare") {
        Some(JournalOperation::WorkspacePrepare)
    } else if exact_bytes(kind, b"setup") {
        Some(JournalOperation::WorkspaceSetup)
    } else if exact_bytes(kind, b"remove") {
        Some(JournalOperation::WorkspaceRemove)
    } else {
        None
    }
}

/// Storage identity is scoped to the exact Sandbox, including every byte of its id.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_owner_rule(disk@, owner@, path_valid, result)))]
pub fn journal_owner(disk: &[u8], owner: &[u8], path_valid: bool) -> bool {
    path_valid && exact_bytes(disk, owner)
}

/// A mutation identifier and both retained digests must fit the journal format.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_header_rule(operation@, request@, payload@, result)))]
pub fn mutation_header(operation: &[u8], request: &[u8], payload: &[u8]) -> bool {
    operation.len() <= 256 && lower_hex(request, 64) && lower_hex(payload, 64)
}

/// The durable schema takes precedence over a stale, absent, or unexpected process generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalMismatch {
    Version,
    Generation,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_binding_rule(
    version, supported, observed, required, result
)))]
pub fn journal_binding(
    version: u32,
    supported: u32,
    observed: Option<u64>,
    required: Option<u64>,
) -> Option<JournalMismatch> {
    if version != supported {
        Some(JournalMismatch::Version)
    } else if observed != required {
        Some(JournalMismatch::Generation)
    } else {
        None
    }
}

/// Both worktree actions hash their own request. Only addition has a base selector.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_binding_rule(operation@, expected@, request@, payload@, components.0, components.1, base, wire, result)))]
pub fn worktree_binding(
    operation: &[u8],
    expected: &[u8],
    request: &[u8],
    payload: &[u8],
    components: (bool, bool),
    base: Option<bool>,
    wire: bool,
) -> bool {
    worktree_identity(wire, operation, expected)
        && components.0
        && components.1
        && base.unwrap_or(true)
        && exact_bytes(request, payload)
}

/// Open and creation bind independently rendered payloads. The other actions reuse the request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AgentEvidence<'a> {
    Skill(&'a [u8], &'a [u8], bool),
    Create(bool, &'a [u8]),
    Open(bool, bool, bool, bool),
    Close(bool, bool, bool),
    Remove(bool, &'a [u8], bool),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mutation_binding_rule(operation@, request@, payload@, evidence, result)))]
pub fn mutation_binding(
    operation: &[u8],
    request: &[u8],
    payload: &[u8],
    evidence: AgentEvidence,
) -> bool {
    match evidence {
        AgentEvidence::Skill(id, digest, valid) => {
            valid
                && exact_bytes(operation, id)
                && exact_bytes(request, digest)
                && exact_bytes(payload, request)
        }
        AgentEvidence::Create(safe, expected) => safe && exact_bytes(operation, expected),
        AgentEvidence::Open(safe, incarnation, home, cwd) => safe && incarnation && home && cwd,
        AgentEvidence::Close(safe, incarnation, wire) => {
            safe && incarnation && wire && exact_bytes(payload, request)
        }
        AgentEvidence::Remove(safe, expected, wire) => {
            safe && exact_bytes(operation, expected) && wire && exact_bytes(payload, request)
        }
    }
}

/// Receipt-specific evidence beyond the operation, request digest and target.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiptEvidence<'a> {
    TargetOnly,
    AgentHome(bool),
    AgentOpen {
        cwd: (&'a [u8], &'a [u8]),
        home: (&'a [u8], &'a [u8]),
        conversation: Option<&'a [u8]>,
    },
    Skill {
        skill: (&'a [u8], &'a [u8]),
        archive: (&'a [u8], &'a [u8]),
    },
    WorktreeRemove(&'a [u8], &'a [u8]),
    WorktreeAdd {
        name: (&'a [u8], &'a [u8]),
        branch: (&'a [u8], &'a [u8]),
        path_matches: bool,
        base: &'a [u8],
    },
}

/// Compare decoded and requested fields, including historical agent restrictions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_binding_rule(actual, expected, evidence, result)))]
pub fn receipt_binding(
    actual: (&[u8], &[u8], &[u8]),
    expected: (&[u8], &[u8], &[u8]),
    evidence: ReceiptEvidence,
) -> bool {
    exact_bytes(actual.0, expected.0)
        && exact_bytes(actual.1, expected.1)
        && exact_bytes(actual.2, expected.2)
        && match evidence {
            ReceiptEvidence::TargetOnly => true,
            ReceiptEvidence::AgentHome(path_matches) => path_matches,
            ReceiptEvidence::AgentOpen {
                cwd,
                home,
                conversation,
            } => conversation.is_none() && exact_bytes(cwd.0, cwd.1) && exact_bytes(home.0, home.1),
            ReceiptEvidence::Skill { skill, archive } => {
                exact_bytes(skill.0, skill.1) && exact_bytes(archive.0, archive.1)
            }
            ReceiptEvidence::WorktreeRemove(name, expected_name) => {
                exact_bytes(name, expected_name)
            }
            ReceiptEvidence::WorktreeAdd {
                name,
                branch,
                path_matches,
                base,
            } => {
                path_matches
                    && exact_bytes(name.0, name.1)
                    && exact_bytes(branch.0, branch.1)
                    && (lower_hex(base, 40) || lower_hex(base, 64))
            }
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SourceCommit<'a> {
    Absent,
    Snapshot,
    Public(&'a [u8]),
}

/// Public snapshots bind the requested commit literally. Private snapshots report a Git object.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_receipt_rule(actual, expected, names, path_matches, resolved@, source, reported, result)))]
pub fn workspace_receipt(
    actual: (&[u8], &[u8], &[u8]),
    expected: (&[u8], &[u8], &[u8]),
    names: (&[u8], &[u8]),
    path_matches: bool,
    resolved: &[u8],
    source: SourceCommit,
    reported: Option<&[u8]>,
) -> bool {
    receipt_binding(actual, expected, ReceiptEvidence::TargetOnly)
        && exact_bytes(names.0, names.1)
        && path_matches
        && (lower_hex(resolved, 40) || lower_hex(resolved, 64))
        && match (source, reported) {
            (SourceCommit::Absent, None) => true,
            (SourceCommit::Snapshot, Some(value)) => lower_hex(value, 40) || lower_hex(value, 64),
            (SourceCommit::Public(commit), Some(value)) => exact_bytes(value, commit),
            _ => false, // Unexpected source or missing commit
        }
}

/// Borrow command output digests from the decoded receipt in their persisted order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SetupCommand<'a> {
    pub index: u32,
    pub exit_code: i32,
    pub stdout: &'a [u8],
    pub stderr: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_receipts_rule(actual, expected, count, commands@, result)))]
pub fn setup_receipts(
    actual: (&[u8], &[u8], &[u8]),
    expected: (&[u8], &[u8], &[u8]),
    count: usize,
    commands: &[SetupCommand],
) -> bool {
    if !install_receipt_identity(
        (actual.0, actual.1, commands.len()),
        (expected.0, expected.1, count),
    ) || !exact_bytes(actual.2, expected.2)
    {
        return false;
    }
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant position <= commands@.len(),
            forall|i: int| 0 <= i < position ==> {
                let row = #[trigger] commands@[i];
                &&& row.index as int == if i > u32::MAX { u32::MAX as int } else { i }
                &&& row.exit_code == 0
                &&& lowercase_hex(row.stdout@,64)
                &&& lowercase_hex(row.stderr@,64)
            },
        decreases commands@.len() - position,
    ))]
    while position < commands.len() {
        let row = commands[position];
        if !crate::enforcement::valid_command_receipt(
            position,
            row.index,
            row.exit_code,
            row.stdout,
            row.stderr,
        ) {
            return false;
        }
        position += 1;
    }
    true
}
