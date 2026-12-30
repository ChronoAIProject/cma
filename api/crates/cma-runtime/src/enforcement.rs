//! Decisions at the supervisor's filesystem, proxy and durable-state boundaries.

#[cfg(verus_keep_ghost)]
include!("enforcement_spec.rs");

/// Decide whether a path reaches a protected path, in either relevant direction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures protected_path_rule(path@, protected@, remove, result)))]
pub fn protected_path(path: &[u8], protected: &[u8], remove: bool) -> bool {
    if path.len() == protected.len() {
        return bytes_at(path, protected, 0);
    }
    if path.len() > protected.len() {
        return path[protected.len()] == b'/' && bytes_at(path, protected, 0);
    }
    remove && (path.is_empty() || (protected[path.len()] == b'/' && bytes_at(protected, path, 0)))
}

/// Compare the exact requested runtime and generation after checking the complete wire identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_identity_rule(sandbox, configured, generation, configured_generation, boot, result)))]
pub fn runtime_identity_matches(
    sandbox: &str,
    configured: &[u8],
    generation: u64,
    configured_generation: u64,
    boot: &[u8],
) -> bool {
    let bytes = sandbox.as_bytes();
    if generation == 0
        || generation != configured_generation
        || bytes.is_empty()
        || bytes.len() > 256
        || !exact_bytes(bytes, configured)
        || boot.len() != 32
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant boot@.len() == 32, index <= boot@.len(),
            forall|i:int| 0 <= i < index ==> boot_digit(#[trigger] boot@[i]),
        decreases boot@.len() - index,
    ))]
    while index < boot.len() {
        if crate::proxy_path::hex_value(boot[index]).is_none() {
            return false;
        }
        index += 1;
    }
    let mut invalid = false;
    let scalars = sandbox.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        scan =>
        invariant
            identity_scan(sandbox@, vstd::std_specs::iter::IteratorSpec::remaining(&scan.iter), invalid),
        ensures
            invalid == identity_control(sandbox@, sandbox@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scan.iter).len()
    ))]
    for scalar in scalars {
        // Unicode General Category Cc defines the control characters identified by char::is_control.
        invalid |= matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}');
    }
    !invalid
}

/// Spend one entry at an allowed depth in the recursive operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_budget_rule(remaining, depth, result)))]
pub fn removal_budget(remaining: usize, depth: usize) -> Option<usize> {
    if remaining == 0 || depth > 64 {
        return None;
    }
    Some(remaining - 1)
}

/// Shared reads use the non-owner scope even if the eventual request is owner-authorized.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shared_file_read_rule(retained, runtime_private, provider_paths@, path@, result)))]
pub fn may_use_shared_file_read(
    retained: bool,
    runtime_private: bool,
    provider_paths: &[&[u8]],
    path: &[u8],
) -> bool {
    retained
        && matches!(
            file_scope(runtime_private, false, provider_paths, path, false),
            FileScope::Allow
        )
}

/// The mode flag accepts the four literal spellings used in the runtime environment.
#[allow(clippy::result_unit_err)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preserve_mode_rule(value, result)))]
pub fn preserve_mode(value: Option<&[u8]>) -> Result<bool, ()> {
    let Some(value) = value else {
        return Ok(false);
    };
    if value.len() == 1 {
        return match value[0] {
            b'0' => Ok(false),
            b'1' => Ok(true),
            _ => Err(()),
        };
    }
    if value.len() == 4 && bytes_at(value, b"true", 0) {
        return Ok(true);
    }
    if value.len() == 5 && bytes_at(value, b"false", 0) {
        return Ok(false);
    }
    Err(())
}

/// Compare one window without computing a potentially overflowing end index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bytes_at_rule(value@, expected@, start as int, result)))]
pub fn bytes_at(value: &[u8], expected: &[u8], start: usize) -> bool {
    if start > value.len() || expected.len() > value.len() - start {
        return false;
    }
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            value@.len() <= usize::MAX,
            start + expected@.len() <= value@.len(),
            offset <= expected@.len(),
            forall|i: int| 0 <= i < offset ==> #[trigger] value@[start + i] == expected@[i],
        decreases expected@.len() - offset,
    ))]
    while offset < expected.len() {
        if value[start + offset] != expected[offset] {
            return false;
        }
        offset += 1;
    }
    true
}

/// Find a complete nonempty byte sequence in the pending response bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_contains_rule(pending@, credential@, result)))]
pub fn response_contains(pending: &[u8], credential: &[u8]) -> bool {
    if credential.is_empty() || credential.len() > pending.len() {
        return false;
    }
    let last = pending.len() - credential.len();
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 < credential@.len() <= pending@.len() <= usize::MAX,
            last == pending@.len() - credential@.len(),
            start <= last + 1,
            forall|i: int| 0 <= i < start ==> !#[trigger] matches_at(pending@, credential@, i),
        decreases last + 1 - start,
    ))]
    while start <= last {
        let found = bytes_at(pending, credential, start);
        #[cfg(verus_keep_ghost)]
        proof! { assert(matches_at(pending@, credential@, start as int) == found); }
        if found {
            return true;
        }
        start += 1;
    }
    false
}

/// Withhold the maximum possible proper credential prefix until more bytes arrive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_release_rule(pending_len, credential_len, ended, result)))]
pub fn response_release(pending_len: usize, credential_len: usize, ended: bool) -> usize {
    if ended || credential_len == 0 {
        return pending_len;
    }
    pending_len.saturating_sub(credential_len - 1)
}

/// Cross-boot recovery must move to a strictly newer fence and a live receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_reexecution_rule(sandbox, action@, accepted, current, prior, next, result)))]
pub fn allow_receiver_reexecution(
    sandbox: bool,
    action: &[u8],
    accepted: u64,
    current: u64,
    prior: (&[u8], Option<&str>),
    next: (&[u8], Option<&str>),
) -> bool {
    if !sandbox || accepted <= current {
        return false;
    }
    let (Some(prior_boot), Some(next_boot)) = (prior.1, next.1) else {
        return false;
    };
    !exact_bytes(prior_boot.as_bytes(), next_boot.as_bytes())
        && ((action.len() == 9 && bytes_at(action, b"bootstrap", 0))
            || (action.len() == 24 && bytes_at(action, b"restore_and_reopen_batch", 0)))
        && generation_at_least(next.0, prior.0)
}

/// SQLite stores receiver generations as byte strings ordered lexicographically.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures generation_order_rule(next@, prior@, result)))]
pub fn generation_at_least(next: &[u8], prior: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= next@.len(), index <= prior@.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] next@[i] == prior@[i],
        decreases next@.len() - index,
    ))]
    while index < next.len() && index < prior.len() {
        if next[index] != prior[index] {
            let greater = next[index] > prior[index];
            #[cfg(verus_keep_ghost)]
            proof! {
                if matches_at(next@, prior@, 0) && next@.len() >= prior@.len() {
                    assert(next@[0int + index as int] == prior@[index as int]);
                }
                if greater {
                    assert(lex_greater_at(next@, prior@, index as int));
                } else {
                    assert forall|i: int| !#[trigger] lex_greater_at(next@, prior@, i) by {
                        if lex_greater_at(next@, prior@, i) && i > index {
                            assert(next@[index as int] == prior@[index as int]);
                        }
                    }
                }
            }
            return greater;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert forall|i: int| !#[trigger] lex_greater_at(next@, prior@, i) by {}
    }
    next.len() >= prior.len()
}

/// Clearing the old outcome keeps only the distinction between started and admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rebound_state_rule(state, result)))]
pub fn rebind_state(state: i64) -> Option<i64> {
    match state {
        4 => None,
        1 => Some(1),
        _ => Some(0),
    }
}

/// The replacement receiver gets a fresh row at the existing admission key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverUpdate<'a> {
    pub scope: &'a str,
    pub operation: &'a str,
    pub generation: &'a [u8],
    pub boot_id: Option<&'a str>,
    pub state: i64,
    pub terminal_rank: Option<i64>,
    pub outcome: Option<&'a [u8]>,
}

/// An indeterminate effect stays with its receiver until it is reconciled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_update_rule(scope, operation, binding, state, result)))]
pub fn receiver_update<'a>(
    scope: &'a str,
    operation: &'a str,
    binding: (&'a [u8], Option<&'a str>),
    state: i64,
) -> Option<ReceiverUpdate<'a>> {
    let state = rebind_state(state)?;
    Some(ReceiverUpdate {
        scope,
        operation,
        generation: binding.0,
        boot_id: binding.1,
        state,
        terminal_rank: None,
        outcome: None,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerationReclaim {
    Refuse,
    Keep,
    Advance,
}

/// A replacement can advance durable home authority and cannot step it back.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures generation_reclaim_rule(requested, stored, result)))]
pub fn generation_reclaim(requested: u64, stored: u64) -> GenerationReclaim {
    if requested < stored {
        GenerationReclaim::Refuse
    } else if requested > stored {
        GenerationReclaim::Advance
    } else {
        GenerationReclaim::Keep
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum InstallationEvidence<'a> {
    Completed,
    Inherited(&'a [u8]),
    Other,
}

#[allow(clippy::result_unit_err)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures installation_authority_rule(evidence, restore, result)))]
pub fn installation_authority(
    evidence: InstallationEvidence<'_>,
    restore: Option<(&[u8], bool)>,
) -> Result<bool, ()> {
    match (evidence, restore) {
        (InstallationEvidence::Completed, None) => Ok(true),
        (InstallationEvidence::Inherited(digest), Some((expected, completed)))
            if digest.len() == expected.len() && bytes_at(digest, expected, 0) =>
        {
            Ok(completed)
        }
        (_, None) => Ok(false),
        _ => Err(()),
    }
}

/// The fifth failure latches a generation before earlier failures can expire.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_history_rule(ages@, result)))]
pub fn restart_expired_prefix(ages: &[u64]) -> Option<usize> {
    if ages.len() >= crate::decisions::FAILURE_LIMIT {
        return None;
    }
    let mut expired = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant ages@.len() < 5, expired <= ages@.len(),
            forall|i: int| 0 <= i < expired ==> #[trigger] ages@[i] >= 600,
        decreases ages@.len() - expired,
    ))]
    while expired < ages.len() && crate::decisions::restart_failure_expired(ages[expired]) {
        expired += 1;
    }
    Some(expired)
}

/// Screen a single selector before passing it as a Git revision argument.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures git_selector_rule(selector, result)))]
pub fn valid_git_selector(selector: &str) -> bool {
    let bytes = selector.as_bytes();
    if bytes.is_empty() || bytes.len() > 255 || bytes[0] == b'-' {
        return false;
    }
    let mut invalid = false;
    let scalars = selector.chars();
    // Unicode White_Space from the Unicode Character Database PropList.txt, plus ASCII C0 and DEL.
    #[cfg_attr(verus_keep_ghost, verus_spec(
        scan =>
        invariant
            bytes@ == selector.spec_bytes(),
            1 <= bytes@.len() <= 255,
            bytes@[0] != b'-',
            selector_scan(selector@, vstd::std_specs::iter::IteratorSpec::remaining(&scan.iter), invalid),
        ensures
            invalid == forbidden_selector(selector@, selector@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scan.iter).len()
    ))]
    for scalar in scalars {
        let spacing = matches!(scalar, '\u{85}' | '\u{a0}' | '\u{1680}');
        invalid |= spacing
            || matches!(scalar, '\0'..='\u{20}' | '\u{7f}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}');
    }
    !invalid
}

/// Only the retained helper roots have a generated sibling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_helper_rule(path@, result)))]
pub fn is_retained_helper_root(path: &[u8]) -> bool {
    if path.len() == 15 && bytes_at(path, b".codex/tmp/arg0", 0) {
        return true;
    }
    let prefix = b".cma/agents/";
    let suffix = b"/home/tmp/arg0";
    if path.len() <= prefix.len() + suffix.len() {
        return false;
    }
    let slot_end = path.len() - suffix.len();
    if !bytes_at(path, prefix, 0) || !bytes_at(path, suffix, slot_end) {
        return false;
    }
    let mut index = prefix.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            12 <= index <= slot_end < path@.len(),
            slot_end == path@.len() - 14,
            matches_at(path@, b".cma/agents/"@, 0),
            matches_at(path@, b"/home/tmp/arg0"@, slot_end as int),
            forall|i: int| 12 <= i < index ==> crate::decisions::archive_slot_alphabet(#[trigger] path@[i]),
        decreases slot_end - index,
    ))]
    while index < slot_end {
        if !matches!(path[index], b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-') {
            return false;
        }
        index += 1;
    }
    true
}

/// Accept an environment variable name with shell-safe spelling and a NUL-free value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_environment_rule(input_name.spec_bytes(), input_value.spec_bytes(), result)))]
pub fn valid_agent_environment(input_name: &str, input_value: &str) -> bool {
    let name = input_name.as_bytes();
    let value = input_value.as_bytes();
    if name.is_empty() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant name@ == input_name.spec_bytes(), value@ == input_value.spec_bytes(),
            name@.len() > 0, index <= name@.len(),
            forall|i: int| 0 <= i < index ==> environment_name_byte(#[trigger] name@[i]),
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        if !matches!(name[index], b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_') {
            return false;
        }
        index += 1;
    }
    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant name@ == input_name.spec_bytes(), value@ == input_value.spec_bytes(),
            name@.len() > 0, index <= value@.len(),
            forall|i: int| 0 <= i < name@.len() ==> environment_name_byte(#[trigger] name@[i]),
            forall|i: int| 0 <= i < index ==> #[trigger] value@[i] != 0,
        decreases value@.len() - index,
    ))]
    while index < value.len() {
        if value[index] == 0 {
            return false;
        }
        index += 1;
    }
    true
}

/// Keep environment values owned by the supervisor out of request overrides.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reserved_environment_rule(name.spec_bytes(), result)))]
pub fn reserved_environment(name: &str) -> bool {
    let name = name.as_bytes();
    (name.len() == 4 && (bytes_at(name, b"HOME", 0) || bytes_at(name, b"PATH", 0)))
        || bytes_at(name, b"CHRONO_", 0)
        || bytes_at(name, b"NYXID_", 0)
}

/// Return the stable wire error metadata for a rejected credential operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_metadata_rule(refusal, result)))]
pub fn credential_metadata(
    refusal: crate::decisions::CredentialRefusal,
) -> (&'static str, &'static str) {
    use crate::decisions::CredentialRefusal;
    match refusal {
        CredentialRefusal::InvalidOperation => (
            "credential_operation_invalid",
            "credential operation id is empty or too large",
        ),
        CredentialRefusal::GithubRouteUnavailable => (
            "credential_github_route_unavailable",
            "runtime does not have a GitHub credential proxy",
        ),
        CredentialRefusal::InstallationPending => (
            "install_not_completed",
            "credential cannot be installed before software installation completes",
        ),
    }
}

/// Match the fixed-size lowercase hexadecimal text stored in authority records.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lower_hex_rule(value@, length, result)))]
pub fn lower_hex(value: &[u8], length: usize) -> bool {
    if value.len() != length {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant value@.len() == length, index <= length,
            forall|i: int| 0 <= i < index ==> lower_hex_digit(#[trigger] value@[i]),
        decreases length - index,
    ))]
    while index < length {
        if !matches!(value[index], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

/// A completed command receipt names its position and records successful execution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_receipt_rule(position, index, exit_code, stdout@, stderr@, result)))]
pub fn valid_command_receipt(
    position: usize,
    index: u32,
    exit_code: i32,
    stdout: &[u8],
    stderr: &[u8],
) -> bool {
    // Preserve the persisted conversion for indices larger than the record format can express.
    let position = if position > u32::MAX as usize {
        u32::MAX
    } else {
        position as u32
    };
    index == position && exit_code == 0 && lower_hex(stdout, 64) && lower_hex(stderr, 64)
}

/// Persist a fence in unsigned big-endian order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fence_encoding_rule(fence, result@)))]
pub fn encode_fence(fence: u64) -> [u8; 8] {
    let mut rest = fence;
    let byte_0 = (rest / 0x100000000000000) as u8;
    rest %= 0x100000000000000;
    let byte_1 = (rest / 0x1000000000000) as u8;
    rest %= 0x1000000000000;
    let byte_2 = (rest / 0x10000000000) as u8;
    rest %= 0x10000000000;
    let byte_3 = (rest / 0x100000000) as u8;
    rest %= 0x100000000;
    let byte_4 = (rest / 0x1000000) as u8;
    rest %= 0x1000000;
    let byte_5 = (rest / 0x10000) as u8;
    rest %= 0x10000;
    let byte_6 = (rest / 0x100) as u8;
    rest %= 0x100;
    [
        byte_0, byte_1, byte_2, byte_3, byte_4, byte_5, byte_6, rest as u8,
    ]
}

/// A stored fence is exactly eight big-endian bytes and names a nonzero epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fence_decoding_rule(bytes@, result)))]
pub fn decode_fence(bytes: &[u8]) -> Option<u64> {
    if bytes.len() != 8 {
        return None;
    }
    let fence = u64::from(bytes[0]) * 0x100000000000000
        + u64::from(bytes[1]) * 0x1000000000000
        + u64::from(bytes[2]) * 0x10000000000
        + u64::from(bytes[3]) * 0x100000000
        + u64::from(bytes[4]) * 0x1000000
        + u64::from(bytes[5]) * 0x10000
        + u64::from(bytes[6]) * 0x100
        + u64::from(bytes[7]);
    if fence == 0 {
        return None;
    }
    Some(fence)
}

/// A terminal failure carries a bounded code and a nonempty, printable detail.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_failure_rule(code@, detail, retryable, result)))]
pub fn terminal_install_failure(code: &[u8], detail: &str, retryable: bool) -> bool {
    if retryable || code.is_empty() || code.len() > 128 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= code@.len() <= 128, !retryable, index <= code@.len(),
            forall|i: int| 0 <= i < index ==> failure_code_byte(#[trigger] code@[i]),
        decreases code@.len() - index,
    ))]
    while index < code.len() {
        if !matches!(code[index], b'a'..=b'z' | b'0'..=b'9' | b'_') {
            return false;
        }
        index += 1;
    }
    let mut count = 0usize;
    let mut invalid_detail = false;
    let characters = detail.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        scalars =>
        invariant
            !retryable, 1 <= code@.len() <= 128, detail@.len() <= usize::MAX,
            forall|i: int| 0 <= i < code@.len() ==> failure_code_byte(#[trigger] code@[i]),
            detail_scan(detail@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter), count, invalid_detail),
        ensures
            count == detail@.len(),
            invalid_detail == invalid_failure_detail(detail@, detail@.len() as int),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len()
    ))]
    for scalar in characters {
        invalid_detail |= matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}')
            && !matches!(scalar, '\n' | '\t');
        count += 1;
    }
    count != 0 && count <= 1_024 && !invalid_detail
}

/// Refuse a complete reflection before releasing any response bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_chunk_rule(pending@, credential@, ended, result)))]
pub fn guarded_chunk(pending: &[u8], credential: &[u8], ended: bool) -> Option<usize> {
    if response_contains(pending, credential) {
        return None;
    }
    Some(response_release(pending.len(), credential.len(), ended))
}

/// Request and response forwarding restrictions for a normalized HTTP header name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proxy_header_rule(name@, result)))]
pub fn proxy_header(name: &[u8]) -> (bool, bool) {
    let common = exact_bytes(name, b"connection")
        || exact_bytes(name, b"proxy-authenticate")
        || exact_bytes(name, b"proxy-authorization")
        || exact_bytes(name, b"te")
        || exact_bytes(name, b"trailer")
        || exact_bytes(name, b"transfer-encoding")
        || exact_bytes(name, b"upgrade");
    (
        common
            || exact_bytes(name, b"authorization")
            || exact_bytes(name, b"open-sandbox-api-key")
            || exact_bytes(name, b"host")
            || exact_bytes(name, b"content-length")
            || exact_bytes(name, b"accept-encoding"),
        common || exact_bytes(name, b"keep-alive"),
    )
}

/// An absent encoding and the literal identity encoding are safe to inspect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proxy_content_encoding_rule(value, result)))]
pub fn proxy_content_encoded(value: Option<&[u8]>) -> bool {
    match value {
        Some(value) => !exact_bytes(value, b"identity"),
        None => false,
    }
}

/// Compare complete byte strings for a literal protocol token.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_bytes_rule(value@, expected@, result)))]
pub fn exact_bytes(value: &[u8], expected: &[u8]) -> bool {
    value.len() == expected.len() && bytes_at(value, expected, 0)
}

/// Immutable replay identity. Both rows and incoming operations use this projection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReplayIdentity<'a> {
    pub scope: &'a [u8],
    pub action: &'a [u8],
    pub origin: &'a [u8],
    pub fingerprint: &'a [u8],
    pub descendants: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayAdmission {
    Mismatch,
    Superseded,
    Current,
}

/// A replay must match every immutable field before consulting the parent barriers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_replay_rule(stored, offered, parents_match, result)))]
pub fn ledger_replay(
    stored: ReplayIdentity<'_>,
    offered: ReplayIdentity<'_>,
    parents_match: bool,
) -> ReplayAdmission {
    if !exact_bytes(stored.scope, offered.scope)
        || !exact_bytes(stored.action, offered.action)
        || !exact_bytes(stored.origin, offered.origin)
        || !exact_bytes(stored.fingerprint, offered.fingerprint)
        || stored.descendants != offered.descendants
    {
        return ReplayAdmission::Mismatch;
    }
    if !parents_match {
        return ReplayAdmission::Superseded;
    }
    ReplayAdmission::Current
}

/// A provider exclusion must name a non-root relative path. Unix Path components
/// ignore internal dots and repeated separators. Keep the original spelling for prefix checks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_path_rule(path@, result)))]
pub fn valid_provider_path(path: &[u8]) -> bool {
    if !crate::decisions::relative_path_bytes(path) || path[0] == b'/' {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            crate::decisions::relative_byte_envelope(path, true), path@[0] != b'/', i <= path@.len(),
            forall|j:int| 0 <= j < i ==> !bad_provider_byte(path@, j),
        decreases path@.len() - i,
    ))]
    while i < path.len() {
        if path[i] == b'.' && (i == 0 || path[i - 1] == b'/') {
            if i == 0 && (i + 1 == path.len() || path[i + 1] == b'/') {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(bad_provider_byte(path@, i as int));
                    assert(exists|k: int| 0 <= k < path@.len() && bad_provider_byte(path@, k));
                }
                return false;
            }
            if i + 1 < path.len()
                && path[i + 1] == b'.'
                && (i + 2 == path.len() || path[i + 2] == b'/')
            {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(bad_provider_byte(path@, i as int));
                    assert(exists|k: int| 0 <= k < path@.len() && bad_provider_byte(path@, k));
                }
                return false;
            }
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileScope {
    Allow,
    PrivateState,
    Unshared,
}

/// Keep runtime state private and restrict which paths a shared grant can reach.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_scope_rule(runtime_private, owner, provider_paths@, path@, remove, result)))]
pub fn file_scope(
    runtime_private: bool,
    owner: bool,
    provider_paths: &[&[u8]],
    path: &[u8],
    remove: bool,
) -> FileScope {
    if runtime_private {
        return FileScope::PrivateState;
    }
    if owner {
        return FileScope::Allow;
    }
    if protected_path(path, b".cma", remove) || protected_path(path, b"cma/.cma", remove) {
        return FileScope::Unshared;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant !runtime_private, !owner, index <= provider_paths@.len(),
            forall|i: int| 0 <= i < index ==> !provider_exclusion_blocks(#[trigger] provider_paths@[i], path@, remove),
        decreases provider_paths@.len() - index,
    ))]
    while index < provider_paths.len() {
        let protected = provider_paths[index];
        if !valid_provider_path(protected) || protected_path(path, protected, remove) {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(provider_exclusion_blocks(provider_paths@[index as int], path@, remove));
                assert(exists|i: int| 0 <= i < provider_paths@.len()
                    && provider_exclusion_blocks(#[trigger] provider_paths@[i], path@, remove));
            }
            return FileScope::Unshared;
        }
        index += 1;
    }
    FileScope::Allow
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayloadRefusal {
    Overflow,
    Limit,
}

/// Advance a contiguous checkpoint payload and distinguish overflow from the archive limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_payload_rule(offset, length, limit, result)))]
pub fn checkpoint_payload(offset: u64, length: u64, limit: u64) -> Result<u64, PayloadRefusal> {
    let Some(end) = offset.checked_add(length) else {
        return Err(PayloadRefusal::Overflow);
    };
    if end > limit {
        return Err(PayloadRefusal::Limit);
    }
    Ok(end)
}

/// Resolve a platform selector against the appropriate field of a proved service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures platform_service_rule(selector@, named, slug@, service@, catalog, result)))]
pub fn platform_service_matches(
    selector: &[u8],
    named: bool,
    slug: &[u8],
    service: &[u8],
    catalog: Option<&[u8]>,
) -> bool {
    if named {
        exact_bytes(selector, slug)
    } else {
        exact_bytes(selector, service)
            || match catalog {
                Some(catalog) => exact_bytes(selector, catalog),
                None => false,
            }
    }
}

/// Only one proved service may authorize a platform selector.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unique_service_rule(first, second, result)))]
pub fn unique_platform_service<T>(first: Option<T>, second: Option<T>) -> Option<T> {
    if second.is_some() {
        None
    } else {
        first
    }
}

/// A home receipt has a zero binding. A runtime receipt needs a valid receiver boot ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_binding_rule(generation@, boot, result)))]
pub fn ledger_binding(generation: [u8; 8], boot: Option<&str>) -> Option<([u8; 8], Option<&str>)> {
    match boot {
        None => Some(([0; 8], None)),
        Some(value) if lower_hex(value.as_bytes(), 32) => Some((generation, Some(value))),
        _ => None,
    }
}

/// An ownerless session follows its original revision. A bound session follows its live owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_session_rule(bound, required, revisions_equal, retired, exact_owner, live, result)))]
pub fn ownership_session_current(
    bound: bool,
    required: bool,
    revisions_equal: bool,
    retired: bool,
    exact_owner: bool,
    live: bool,
) -> bool {
    if bound {
        required && !retired && exact_owner && live
    } else {
        !required && revisions_equal
    }
}

/// Initial-publication recovery is limited to the original, unrestored generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_generation_rule(generation, result)))]
pub fn initial_home_generation(generation: u64) -> bool {
    generation == 1
}

/// Check the inherited installation receipt against its recorded authority digests.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bootstrap_receipt_rule(operation_length, blank, control, request@, restore@, inherited, result)))]
pub fn bootstrap_receipt_valid(
    operation_length: usize,
    blank: bool,
    control: bool,
    request: &[u8],
    restore: &[u8],
    inherited: bool,
) -> bool {
    !blank
        && operation_length <= 256
        && !control
        && lower_hex(request, 64)
        && lower_hex(restore, 64)
        && inherited
}

/// A denied reservation returns its exact storage refusal and no executable write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_reserve_rule(update, reserve, result)))]
pub fn reserve_receiver<'a, E>(
    update: ReceiverUpdate<'a>,
    reserve: Result<(), E>,
) -> Result<ReceiverUpdate<'a>, E> {
    match reserve {
        Ok(()) => Ok(update),
        Err(reason) => Err(reason),
    }
}

/// Custody and ordinary access bits of an observed filesystem object.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FileSecurity {
    pub device: i128,
    pub inode: u64,
    pub uid: u32,
    pub gid: u32,
    pub mode: u64,
}

/// A reopened descriptor must still identify the same object and policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_security_rule(before, after, result)))]
pub fn same_file_security(before: FileSecurity, after: FileSecurity) -> bool {
    before.device == after.device
        && before.inode == after.inode
        && before.uid == after.uid
        && before.gid == after.gid
        && before.mode == after.mode
}

/// Identity and change indicators from a regular file's stat snapshot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FileObservation {
    pub security: FileSecurity,
    pub links: u128,
    pub size: i64,
    pub modified: (i64, i64),
    pub changed: (i64, i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_observation_rule(before, after, result)))]
pub fn same_file_observation(before: FileObservation, after: FileObservation) -> bool {
    same_file_security(before.security, after.security)
        && before.links == after.links
        && before.size == after.size
        && before.modified.0 == after.modified.0
        && before.modified.1 == after.modified.1
        && before.changed.0 == after.changed.0
        && before.changed.1 == after.changed.1
}

/// The xattr query must fail with the platform's ENODATA.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acl_absence_rule(size, errno, enodata, result)))]
pub fn acl_absent(size: isize, errno: Option<i32>, enodata: i32) -> bool {
    size < 0 && errno == Some(enodata)
}
