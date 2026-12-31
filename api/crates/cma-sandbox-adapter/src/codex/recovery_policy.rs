#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recovery_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_boot_rule(boot, valid)
))]
pub fn codex_recovery_boot(boot: &[u8]) -> bool {
    boot.len() == 32 && boot.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == recovery_hex_byte(*byte)))]
        |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_agent_rule(agent, valid)
))]
pub fn codex_recovery_agent(agent: &[u8]) -> bool {
    if agent.len() != 36
        || agent[0] != b'a'
        || agent[1] != b'g'
        || agent[2] != b't'
        || agent[3] != b'_'
    {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            agent.len() == 36,
            (agent@[0], agent@[1], agent@[2], agent@[3]) == (b'a', b'g', b't', b'_'),
            forall |i: int| 4 <= i < index ==> recovery_hex_byte(#[trigger] agent@[i]),
    ))]
    for index in 4..36 {
        let byte = agent[index];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 4 <= i < 36 && !recovery_hex_byte(#[trigger] agent@[i])) by {
                    assert(4 <= index < 36);
                    assert(!recovery_hex_byte(agent@[index as int]));
                };
            }
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_cardinality_rule(conversations, valid)
))]
pub fn codex_recovery_cardinality(conversations: usize) -> bool {
    conversations <= 16
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_ledger_count_rule(journals, authorities, valid)
))]
pub fn codex_recovery_ledger_count(journals: u64, authorities: u64) -> bool {
    journals <= 128 && authorities <= 128 - journals
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_plan_size_rule(bytes, valid)
))]
pub fn codex_recovery_plan_size(bytes: usize) -> bool {
    bytes <= 64 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CodexRecoveryReason {
    Deadline,
    Unavailable,
    MissingHistory,
    CorruptHistory,
    BootMismatch,
    HomeChanged,
    LedgerFormatUnproved,
    LedgerHeld,
    NativeChanged,
    Ineligible,
}

// The reason codes are emitted by the bundled recovery.py, recovery_io.py and recovery_ledger.py.
#[cfg_attr(verus_keep_ghost, verus_spec(reason => ensures
    codex_recovery_reason_rule(code, reason)
))]
pub fn codex_recovery_reason(code: &str) -> CodexRecoveryReason {
    use CodexRecoveryReason::*;
    if code == "deadline" {
        return Deadline;
    }
    if code == "evidence_unavailable" {
        return Unavailable;
    }
    if code == "history_missing" {
        return MissingHistory;
    }
    if code == "history_incomplete"
        || code == "history_invalid"
        || code == "history_prefix_changed"
        || code == "history_replaced"
        || code == "history_identity"
        || code == "history_descriptor"
        || code == "history_symlink"
        || code == "history_path"
        || code == "history_limit"
        || code == "turn_identity"
        || code == "turn_limit"
        || code == "native_turn_unsettled"
        || code == "native_turn_restarted"
    {
        return CorruptHistory;
    }
    if code == "boot_changed" {
        return BootMismatch;
    }
    if code == "home_changed" {
        return HomeChanged;
    }
    if code == "ledger_format_unproved" {
        return LedgerFormatUnproved;
    }
    if code == "ledger_capacity"
        || code == "ledger_unproved"
        || code == "ledger_unsettled"
        || code == "ledger_process_scope_used"
    {
        return LedgerHeld;
    }
    if code == "ledger_changed"
        || code == "supervisor_changed"
        || code == "pid_reused"
        || code == "untracked_process"
        || code == "process_reappeared"
    {
        return NativeChanged;
    }
    Ineligible
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CodexRecoveryReply {
    Malformed,
    Pass,
    Refused(CodexRecoveryReason),
    Retry(CodexRecoveryReason),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    codex_recovery_reply_rule(version, status, code, action, result)
))]
pub fn codex_recovery_reply(
    version: Option<i64>,
    status: Option<&str>,
    code: Option<&str>,
    action: Option<&str>,
) -> CodexRecoveryReply {
    if version != Some(1) {
        return CodexRecoveryReply::Malformed;
    }
    if status != Some("refused") {
        return CodexRecoveryReply::Pass;
    }
    let reason = codex_recovery_reason(match code {
        Some(code) => code,
        None => "",
    });
    if action == Some("inspect")
        && matches!(
            reason,
            CodexRecoveryReason::Unavailable | CodexRecoveryReason::Deadline
        )
    {
        CodexRecoveryReply::Retry(reason)
    } else {
        CodexRecoveryReply::Refused(reason)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CodexRecoveryBootStatus {
    ChangedBoot,
    RestorePending,
    Ready,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    codex_recovery_boot_status_rule(requested, observed, pending, result)
))]
pub fn codex_recovery_boot_status(
    requested: &str,
    observed: &str,
    pending: bool,
) -> CodexRecoveryBootStatus {
    if requested != observed {
        CodexRecoveryBootStatus::ChangedBoot
    } else if pending {
        CodexRecoveryBootStatus::RestorePending
    } else {
        CodexRecoveryBootStatus::Ready
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CodexNonexecutingIdentity<'a> {
    pub version: u32,
    pub runtime: &'a str,
    pub request_digest: &'a str,
    pub home: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_nonexecuting_identity_rule(admitted, fresh, valid)
))]
pub fn codex_recovery_nonexecuting_identity(
    admitted: CodexNonexecutingIdentity<'_>,
    fresh: CodexNonexecutingIdentity<'_>,
) -> bool {
    admitted.version == fresh.version
        && admitted.runtime == fresh.runtime
        && admitted.request_digest == fresh.request_digest
        && admitted.home == fresh.home
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_quiesced_rule(status, expected, observed, valid)
))]
pub fn codex_recovery_quiesced(
    status: Option<&str>,
    expected: &str,
    observed: Option<&str>,
) -> bool {
    status == Some("quiesced") && observed == Some(expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_quiesce_id_rule(operation, valid)
))]
pub fn codex_recovery_quiesce_id(operation: &str) -> bool {
    let len = operation.as_bytes().len();
    if len == 0 || len > 256 {
        return false;
    }
    let mut scalars = operation.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            len == operation.spec_bytes().len(),
            0 < len <= 256,
            codex_recovery_control_prefix(
                operation@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars),
            ),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return true;
        };
        // Rust char::is_control uses Unicode General Category Cc: https://doc.rust-lang.org/1.96.1/std/primitive.char.html#method.is_control
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures
    codex_recovery_inspection_shape_rule(status, runtime_same, agents_same, action, bound)
))]
pub fn codex_recovery_inspection_shape(
    status: Option<&str>,
    runtime_same: bool,
    agents_same: bool,
    action: Option<&str>,
) -> Option<bool> {
    if status != Some("inspected") || !runtime_same || !agents_same {
        return None;
    }
    Some(action == Some("inspect_idle"))
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_plan_shape_rule(fields, bytes, valid)
))]
pub fn codex_recovery_plan_shape(fields: Option<usize>, bytes: usize) -> bool {
    match fields {
        Some(fields) => fields > 0 && codex_recovery_plan_size(bytes),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_agent_unseen_rule(previous, candidate, valid)
))]
pub fn codex_recovery_agent_unseen(previous: &[&str], candidate: &str) -> bool {
    let unmatched = previous.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == ((*row)@ != candidate@)))]
        |row| *row != candidate,
    );
    unmatched
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    codex_recovery_idle_shape_rule(ready, format, valid)
))]
pub fn codex_recovery_idle_shape(ready: Option<bool>, format: Option<&str>) -> bool {
    ready == Some(true) && format == Some("legacy_v1_unused_process_scope")
}
