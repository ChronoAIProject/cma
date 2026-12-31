//! Publication and recovery decisions for the installation journal.

use crate::admission::{InstallPhase, SetupCommand};
use crate::enforcement::{bytes_at, exact_bytes};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("install_state_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STATE_FILE: &str = "install-v2.json";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const TEMP_PREFIX: &str = ".install-";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const TEMP_SUFFIX: &str = ".tmp";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_STATE_BYTES: u64 = 2 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallFile {
    Canonical,
    Temporary,
}

/// Classify only the journal's canonical name and its historical temporary namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_filename_rule(name@, result)))]
pub fn install_filename(name: &[u8]) -> Option<InstallFile> {
    let canonical = STATE_FILE.as_bytes();
    let prefix = TEMP_PREFIX.as_bytes();
    let suffix = TEMP_SUFFIX.as_bytes();
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(canonical@ =~= b"install-v2.json"@) by (compute);
        assert(prefix@ =~= b".install-"@) by (compute);
        assert(suffix@ =~= b".tmp"@) by (compute);
    }
    if exact_bytes(name, canonical) {
        return Some(InstallFile::Canonical);
    }
    if name.len() > 128 || name.len() < suffix.len() {
        return None;
    }
    if !bytes_at(name, prefix, 0) || !bytes_at(name, suffix, name.len() - suffix.len()) {
        return None;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= name@.len() <= 128,
            !same_bytes(name@, b"install-v2.json"@),
            matches_at(name@, b".install-"@, 0),
            matches_at(name@, b".tmp"@, name@.len() - 4),
            forall|i: int| 0 <= i < index ==> install_name_byte(#[trigger] name@[i]),
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        if !matches!(name[index], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-') {
            #[cfg(verus_keep_ghost)]
            proof! { assert(!install_name_byte(name@[index as int])); }
            return None;
        }
        index += 1;
    }
    Some(InstallFile::Temporary)
}

/// Enumeration stops before the 33rd entry, even when that entry has an I/O error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_entry_bound_rule(index, result)))]
pub fn install_entry_bound(index: usize) -> bool {
    index != 32
}

/// Metadata must describe a regular file within the journal's size bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_file_bound_rule(regular, size, result)))]
pub fn install_file_bound(regular: bool, size: u64) -> bool {
    regular && size <= MAX_STATE_BYTES
}

/// Check the encoded or read-back size, including growth after the metadata check.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_byte_bound_rule(size, result)))]
pub fn install_byte_bound(size: u64) -> bool {
    size <= MAX_STATE_BYTES
}

/// An unpublished record can be resumed only after the bytes already written.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_staged_suffix_rule(encoded@, written@, result)))]
pub fn install_staged_suffix(encoded: &[u8], written: &[u8]) -> Option<usize> {
    if bytes_at(encoded, written, 0) {
        Some(written.len())
    } else {
        None
    }
}

/// Only a Started record may claim the canonical name via initial publication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_initial_rule(phase, result)))]
pub fn install_initial_allowed(phase: InstallPhase) -> bool {
    matches!(phase, InstallPhase::Started)
}

/// A Started record cannot be published as a replacement outcome.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_terminal_rule(phase, result)))]
pub fn install_terminal(phase: InstallPhase) -> bool {
    !matches!(phase, InstallPhase::Started)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallRecoveryInput<R, I> {
    Started(R),
    Completed,
    Inherited(I),
    Terminal,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallRecovery<R, I> {
    Absent,
    MarkIndeterminate(R),
    Completed,
    Inherited(I),
    Terminal,
}

/// A Started intent survives a restart as an indeterminate outcome without executing again.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_recovery_rule(record, result)))]
pub fn install_recovery<R, I>(record: Option<InstallRecoveryInput<R, I>>) -> InstallRecovery<R, I> {
    match record {
        None => InstallRecovery::Absent,
        Some(InstallRecoveryInput::Started(request)) => InstallRecovery::MarkIndeterminate(request),
        Some(InstallRecoveryInput::Completed) => InstallRecovery::Completed,
        Some(InstallRecoveryInput::Inherited(receipt)) => InstallRecovery::Inherited(receipt),
        Some(InstallRecoveryInput::Terminal) => InstallRecovery::Terminal,
    }
}

/// The legacy partial-write exception is available only during recovery of a temporary file.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_partial_decode_rule(recover, kind, eof, result)))]
pub fn legacy_partial_decode(recover: bool, kind: InstallFile, eof: bool) -> bool {
    recover && matches!(kind, InstallFile::Temporary) && eof
}

/// A partial write may be discarded only when its exact canonical intent still prevents replay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_partial_discard_rule(phase, found@, intended@, result)))]
pub fn legacy_partial_discard(phase: InstallPhase, found: &[u8], intended: &[u8]) -> bool {
    matches!(phase, InstallPhase::Started) && exact_bytes(found, intended)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct InstallRequestView<'a> {
    pub operation: &'a [u8],
    pub digest: &'a [u8],
    pub commands: &'a [String],
    pub timeout: u64,
    pub total_timeout: u64,
    pub output_limit: u32,
}

/// A staged outcome follows the exact retained request, including every execution field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_request_match_rule(left, right, result)))]
pub fn install_request_matches(
    left: InstallRequestView<'_>,
    right: InstallRequestView<'_>,
) -> bool {
    if !exact_bytes(left.operation, right.operation)
        || !exact_bytes(left.digest, right.digest)
        || left.timeout != right.timeout
        || left.total_timeout != right.total_timeout
        || left.output_limit != right.output_limit
        || left.commands.len() != right.commands.len()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.commands@.len() == right.commands@.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] left.commands@[i])@ == right.commands@[i]@,
        decreases left.commands@.len() - index,
    ))]
    while index < left.commands.len() {
        if left.commands[index].as_str() != right.commands[index].as_str() {
            return false;
        }
        index += 1;
    }
    true
}

/// An inherited record cannot supply the request that authorizes a replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_replacement_request_rule(current, candidate, phase, result)))]
pub fn install_replacement_request(
    current: Option<InstallRequestView<'_>>,
    candidate: Option<InstallRequestView<'_>>,
    phase: InstallPhase,
) -> bool {
    match (current, candidate) {
        (Some(before), Some(after)) => {
            install_terminal(phase) && install_request_matches(before, after)
        }
        _ => false,
    }
}

/// Preserve all four fields and the order of each stored command observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_command_match_rule(left@, right@, result)))]
pub fn install_command_matches(left: &[SetupCommand<'_>], right: &[SetupCommand<'_>]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left@.len() == right@.len(),
            forall|i: int| 0 <= i < index ==> same_install_command(#[trigger] left@[i], right@[i]),
        decreases left@.len() - index,
    ))]
    while index < left.len() {
        let old = left[index];
        let new = right[index];
        if old.index != new.index
            || old.exit_code != new.exit_code
            || !exact_bytes(old.stdout, new.stdout)
            || !exact_bytes(old.stderr, new.stderr)
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallOutcomeView<'a> {
    Started,
    Completed {
        operation: &'a [u8],
        digest: &'a [u8],
        commands: &'a [SetupCommand<'a>],
    },
    Failed {
        code: &'a [u8],
        detail: &'a [u8],
        retryable: bool,
    },
    Indeterminate,
    Inherited {
        operation: &'a [u8],
        digest: &'a [u8],
        restore_digest: &'a [u8],
        installation_inherited: bool,
    },
}

/// Comparing existing and desired records includes the outcome tag and every stored outcome field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_outcome_match_rule(left, right, result)))]
pub fn install_outcome_matches(
    left: InstallOutcomeView<'_>,
    right: InstallOutcomeView<'_>,
) -> bool {
    use InstallOutcomeView::*;
    match (left, right) {
        (Started, Started) | (Indeterminate, Indeterminate) => true,
        (
            Completed {
                operation,
                digest,
                commands,
            },
            Completed {
                operation: other_operation,
                digest: other_digest,
                commands: other_commands,
            },
        ) => {
            exact_bytes(operation, other_operation)
                && exact_bytes(digest, other_digest)
                && install_command_matches(commands, other_commands)
        }
        (
            Failed {
                code,
                detail,
                retryable,
            },
            Failed {
                code: other_code,
                detail: other_detail,
                retryable: other_retryable,
            },
        ) => {
            exact_bytes(code, other_code)
                && exact_bytes(detail, other_detail)
                && retryable == other_retryable
        }
        (
            Inherited {
                operation,
                digest,
                restore_digest,
                installation_inherited,
            },
            Inherited {
                operation: other_operation,
                digest: other_digest,
                restore_digest: other_restore_digest,
                installation_inherited: other_installation_inherited,
            },
        ) => {
            exact_bytes(operation, other_operation)
                && exact_bytes(digest, other_digest)
                && exact_bytes(restore_digest, other_restore_digest)
                && installation_inherited == other_installation_inherited
        }
        _ => false,
    }
}

/// Borrow all fields of a decoded record that determine whether publication is a replay.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InstallRecordView<'a> {
    pub version: u8,
    pub sandbox: &'a [u8],
    pub request: Option<InstallRequestView<'a>>,
    pub outcome: InstallOutcomeView<'a>,
}

/// The already staged record and desired record must agree in full before a retry can publish.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_record_match_rule(left, right, result)))]
pub fn install_record_matches(left: InstallRecordView<'_>, right: InstallRecordView<'_>) -> bool {
    left.version == right.version
        && exact_bytes(left.sandbox, right.sandbox)
        && match (left.request, right.request) {
            (None, None) => true,
            (Some(before), Some(after)) => install_request_matches(before, after),
            _ => false,
        }
        && install_outcome_matches(left.outcome, right.outcome)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallReconcile {
    Promote,
    DiscardDuplicate,
    Conflict,
}

/// Promote the agreed outcome over a Started intent. A terminal record can only be retained unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures install_reconcile_rule(current, staged, result)))]
pub fn install_reconcile(
    current: InstallRecordView<'_>,
    staged: InstallRecordView<'_>,
) -> InstallReconcile {
    if matches!(current.outcome, InstallOutcomeView::Started) {
        InstallReconcile::Promote
    } else if install_record_matches(current, staged) {
        InstallReconcile::DiscardDuplicate
    } else {
        InstallReconcile::Conflict
    }
}
