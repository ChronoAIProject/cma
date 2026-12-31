//! Fixed log codes from the bundled Codex recovery inspector.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("recovery_refusal_code_spec.rs");

// The bundled recovery.py, recovery_io.py and recovery_ledger.py supply these refusal codes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PROVIDER_CODES: [&str; 80] = [
    "binary_changed",
    "binary_limit",
    "boot_changed",
    "boot_lock_invalid",
    "bridge_changed",
    "bridge_topology",
    "bridge_unsupported",
    "cwd_mismatch",
    "deadline",
    "desktop_changed",
    "desktop_environment",
    "desktop_identity",
    "desktop_limit",
    "evidence_unavailable",
    "fd_limit",
    "history_descriptor",
    "history_identity",
    "history_incomplete",
    "history_invalid",
    "history_limit",
    "history_missing",
    "history_path",
    "history_prefix_changed",
    "history_replaced",
    "history_symlink",
    "home_changed",
    "journal_limit",
    "journal_lock_invalid",
    "journal_mismatch",
    "launcher_topology",
    "launcher_unsupported",
    "ledger_capacity",
    "ledger_changed",
    "ledger_format_unproved",
    "ledger_process_scope_used",
    "ledger_unproved",
    "ledger_unsettled",
    "native_topology",
    "native_topology_changed",
    "native_turn_restarted",
    "native_turn_unsettled",
    "native_unsupported",
    "pid_reused",
    "pidfd_unavailable",
    "plan_limit",
    "plan_mismatch",
    "process_changed",
    "process_clock_uncertain",
    "process_limit",
    "process_reappeared",
    "relay_agent_scope",
    "relay_child_process",
    "relay_executable_mismatch",
    "relay_identity",
    "relay_limit",
    "request_invalid",
    "request_limit",
    "response_limit",
    "size_limit",
    "socket_diagnostic_unsupported",
    "socket_evidence",
    "socket_limit",
    "socket_peer_missing",
    "stdin_not_pipe",
    "stdin_owner_mismatch",
    "stdio_changed",
    "stdio_inheritance",
    "stdio_shape",
    "stdio_shared",
    "stdio_socket_kind",
    "supervisor_changed",
    "supervisor_identity",
    "supervisor_topology",
    "turn_identity",
    "turn_limit",
    "turn_timestamp",
    "unowned_process",
    "unsafe_file",
    "unsafe_path",
    "untracked_process",
];

// Rule — Emit the exact allowlisted provider code or the fixed redaction result.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures codex_recovery_redaction_rule(raw, result)))]
pub fn redact(raw: Option<&str>) -> &'static str {
    let Some(code) = raw else {
        return "missing_or_invalid_code";
    };
    let codes = PROVIDER_CODES;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= codes.len(),
            codes@ == PROVIDER_CODES@,
            raw matches Some(original) && original@ == code@,
            forall |i: int| 0 <= i < index ==> #[trigger] codes@[i]@ != code@,
        decreases codes.len() - index,
    ))]
    while index < codes.len() {
        let allowed = codes[index];
        if allowed == code {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(allowed@ == code@);
                assert(raw matches Some(original) && original@ == code@);
                assert(codex_recovery_code_listed(code)) by {
                    assert(0 <= (index as int) < PROVIDER_CODES@.len());
                    assert(PROVIDER_CODES@[index as int]@ == code@);
                };
                assert(codex_recovery_redaction_rule(raw, allowed));
            }
            return allowed;
        }
        index += 1;
    }
    "unknown_code"
}
