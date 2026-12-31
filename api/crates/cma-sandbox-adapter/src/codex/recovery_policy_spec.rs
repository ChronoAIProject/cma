use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn recovery_hex_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn codex_recovery_boot_rule(boot: &[u8], valid: bool) -> bool {
    let bytes = boot@;
    valid == (bytes.len() == 32 && forall |i: int| 0 <= i < 32 ==> recovery_hex_byte(#[trigger] bytes[i]))
}

pub open spec fn codex_recovery_agent_rule(agent: &[u8], valid: bool) -> bool {
    let bytes = agent@;
    valid == (bytes.len() == 36 && (bytes[0], bytes[1], bytes[2], bytes[3]) == (97u8, 103u8, 116u8, 95u8)
        && forall |i: int| 4 <= i < 36 ==> recovery_hex_byte(#[trigger] bytes[i]))
}

pub open spec fn codex_recovery_cardinality_rule(conversations: usize, valid: bool) -> bool {
    !valid == (16 < conversations)
}

pub open spec fn codex_recovery_ledger_count_rule(journals: u64, authorities: u64, valid: bool) -> bool {
    valid == ((journals as int) + (authorities as int) <= 128)
}

pub open spec fn codex_recovery_plan_size_rule(bytes: usize, valid: bool) -> bool {
    !valid == (65536 < bytes)
}


pub open spec fn codex_recovery_reason_rule(code: &str, reason: CodexRecoveryReason) -> bool {
    let text = code@;
    let malformed_history = seq![
        "history_incomplete"@, "history_invalid"@, "history_prefix_changed"@,
        "history_replaced"@, "history_identity"@, "history_descriptor"@, "history_symlink"@,
        "history_path"@, "history_limit"@, "turn_identity"@, "turn_limit"@,
        "native_turn_unsettled"@, "native_turn_restarted"@,
    ].contains(text);
    let ledger_held = seq![
        "ledger_capacity"@, "ledger_unproved"@, "ledger_unsettled"@, "ledger_process_scope_used"@,
    ].contains(text);
    let native_changed = seq![
        "ledger_changed"@, "supervisor_changed"@, "pid_reused"@, "untracked_process"@, "process_reappeared"@,
    ].contains(text);
    &&& (reason is Deadline) <==> text == "deadline"@
    &&& (reason is Unavailable) <==> text == "evidence_unavailable"@
    &&& (reason is MissingHistory) <==> text == "history_missing"@
    &&& (reason is CorruptHistory) <==> malformed_history
    &&& (reason is BootMismatch) <==> text == "boot_changed"@
    &&& (reason is HomeChanged) <==> text == "home_changed"@
    &&& (reason is LedgerFormatUnproved) <==> text == "ledger_format_unproved"@
    &&& (reason is LedgerHeld) <==> ledger_held
    &&& (reason is NativeChanged) <==> native_changed
}

pub open spec fn option_text(value: Option<&str>) -> Option<Seq<char>> {
    match value { Some(text) => Some(text@), None => None }
}

pub open spec fn codex_recovery_reply_rule(
    version: Option<i64>, status: Option<&str>, code: Option<&str>,
    action: Option<&str>, result: CodexRecoveryReply,
) -> bool {
    let refused = option_text(status) == Some("refused"@);
    let inspect = option_text(action) == Some("inspect"@);
    let reason_text = match code { Some(text) => text, None => "" };
    let temporary = reason_text@ == "deadline"@ || reason_text@ == "evidence_unavailable"@;
    match result {
        CodexRecoveryReply::Malformed => version != Some(1),
        CodexRecoveryReply::Pass => version == Some(1) && !refused,
        CodexRecoveryReply::Retry(reason) => version == Some(1) && refused && inspect && temporary
            && codex_recovery_reason_rule(reason_text, reason),
        CodexRecoveryReply::Refused(reason) => version == Some(1) && refused && !(inspect && temporary)
            && codex_recovery_reason_rule(reason_text, reason),
    }
}

pub open spec fn codex_recovery_boot_status_rule(
    requested: &str, observed: &str, pending: bool, result: CodexRecoveryBootStatus,
) -> bool {
    match result {
        CodexRecoveryBootStatus::ChangedBoot => requested@ != observed@,
        CodexRecoveryBootStatus::RestorePending => requested@ == observed@ && pending,
        CodexRecoveryBootStatus::Ready => requested@ == observed@ && !pending,
    }
}

pub open spec fn codex_recovery_nonexecuting_identity_rule(
    admitted: CodexNonexecutingIdentity<'_>, fresh: CodexNonexecutingIdentity<'_>, valid: bool,
) -> bool {
    let before = (admitted.version, admitted.runtime@, admitted.request_digest@, admitted.home@);
    let after = (fresh.version, fresh.runtime@, fresh.request_digest@, fresh.home@);
    valid == (before == after)
}

pub open spec fn codex_recovery_quiesced_rule(
    status: Option<&str>, expected: &str, observed: Option<&str>, valid: bool,
) -> bool {
    valid == (option_text(status) == Some("quiesced"@)
        && option_text(observed) == Some(expected@))
}


pub open spec fn recovery_control(scalar: char) -> bool {
    let value = scalar as u32;
    value < 32 || 127 <= value < 160
}

pub open spec fn codex_recovery_control_prefix(text: Seq<char>, remaining: Seq<char>) -> bool {
    let consumed = text.len() - remaining.len();
    &&& 0 <= consumed <= text.len()
    &&& remaining =~= text.skip(consumed)
    &&& forall |i: int| 0 <= i < consumed ==> !recovery_control(#[trigger] text[i])
}

pub open spec fn codex_recovery_quiesce_id_rule(operation: &str, valid: bool) -> bool {
    valid == (0 < operation.spec_bytes().len() <= 256
        && forall |i: int| 0 <= i < operation@.len() ==> !recovery_control(#[trigger] operation@[i]))
}

pub open spec fn codex_recovery_inspection_shape_rule(
    status: Option<&str>, runtime_same: bool, agents_same: bool, action: Option<&str>, bound: Option<bool>,
) -> bool {
    let admitted = option_text(status) == Some("inspected"@) && runtime_same && agents_same;
    match bound {
        None => !admitted,
        Some(require_idle) => admitted && require_idle == (option_text(action) == Some("inspect_idle"@)),
    }
}

pub open spec fn codex_recovery_plan_shape_rule(fields: Option<usize>, bytes: usize, valid: bool) -> bool {
    valid == (exists |n: usize| fields == Some(n) && n > 0 && bytes <= 65536)
}

pub open spec fn codex_recovery_agent_unseen_rule(
    previous: &[&str], candidate: &str, valid: bool,
) -> bool {
    valid == (forall |i: int| 0 <= i < previous@.len() ==> (#[trigger] previous@[i])@ != candidate@)
}

pub open spec fn codex_recovery_idle_shape_rule(
    ready: Option<bool>, format: Option<&str>, valid: bool,
) -> bool {
    valid == (ready == Some(true) && option_text(format) == Some("legacy_v1_unused_process_scope"@))
}

}
