//! Decisions over plain data used by platform settings, profiles and storage.

use crate::platform::ConcurrencySettings;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}

#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_RELAY_REQUESTS: u16 = 4096;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActivityQueryIndex {
    Unhinted,
    Global,
    Audit,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_duplicate_batch_rule(write_concern_error, codes, result)))]
pub fn confirmed_activity_duplicate_batch(write_concern_error: bool, codes: &[i32]) -> bool {
    if write_concern_error || codes.is_empty() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= codes.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] codes@[i] == 11000,
        decreases codes.len() - index,
    ))]
    while index < codes.len() {
        if codes[index] != 11000 {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_index_rule(exclude_successful_reads, actor_filtered, action_filtered, audit_ready, global_ready, result)))]
pub fn activity_query_index(
    exclude_successful_reads: bool,
    actor_filtered: bool,
    action_filtered: bool,
    audit_ready: bool,
    global_ready: bool,
) -> ActivityQueryIndex {
    if !exclude_successful_reads || actor_filtered || action_filtered {
        ActivityQueryIndex::Unhinted
    } else if audit_ready {
        ActivityQueryIndex::Audit
    } else if global_ready {
        ActivityQueryIndex::Global
    } else {
        ActivityQueryIndex::Unhinted
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_FILE_PREVIEWS: u16 = 8;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_AGENT_OPENS: u16 = (128 - 4) / 3;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MIN_IDLE_SECONDS: u64 = 60;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_IDLE_SECONDS: u64 = 86_400;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ConcurrencyRefusal {
    OrdinaryRelay,
    FilePreview,
    AgentOpen,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures concurrency_rule(relay, previews, opens, result)))]
pub fn concurrency_refusal(
    relay: Option<u16>,
    previews: Option<u16>,
    opens: Option<u16>,
) -> Option<ConcurrencyRefusal> {
    if matches!(relay, Some(value) if value == 0 || value > MAX_RELAY_REQUESTS) {
        Some(ConcurrencyRefusal::OrdinaryRelay)
    } else if matches!(previews, Some(value) if value == 0 || value > MAX_FILE_PREVIEWS) {
        Some(ConcurrencyRefusal::FilePreview)
    } else if matches!(opens, Some(value) if value == 0 || value > MAX_AGENT_OPENS) {
        Some(ConcurrencyRefusal::AgentOpen)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SettingsFacts {
    pub checkpoint_seconds: u64,
    pub idle_seconds: u64,
    pub grace_valid: bool,
    pub owner_limit: u32,
    pub visitor_limit: u32,
    pub sandbox_revision: u32,
    pub workspace_revision: u32,
    pub agent_revision: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SettingsRefusal {
    CheckpointInterval,
    IdleInterval,
    GraceTimestamp,
    OwnerLimit,
    VisitorLimit,
    SandboxRevision,
    WorkspaceRevision,
    AgentRevision,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_rule(facts, result)))]
pub fn settings_refusal(facts: SettingsFacts) -> Option<SettingsRefusal> {
    use SettingsRefusal::*;
    if facts.checkpoint_seconds < 60 || facts.checkpoint_seconds > 86_400 {
        Some(CheckpointInterval)
    } else if facts.idle_seconds < MIN_IDLE_SECONDS || facts.idle_seconds > MAX_IDLE_SECONDS {
        Some(IdleInterval)
    } else if !facts.grace_valid {
        Some(GraceTimestamp)
    } else if facts.owner_limit > u16::MAX as u32 {
        Some(OwnerLimit)
    } else if facts.visitor_limit > u16::MAX as u32 {
        Some(VisitorLimit)
    } else if facts.sandbox_revision == 0 {
        Some(SandboxRevision)
    } else if facts.workspace_revision == 0 {
        Some(WorkspaceRevision)
    } else if facts.agent_revision == 0 {
        Some(AgentRevision)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_open_rule(sessions, requests, result)))]
pub fn agent_open_limit(sessions: usize, requests: usize) -> u16 {
    let available = if sessions < requests {
        sessions
    } else {
        requests
    };
    let share = available / 3;
    if share < 1 {
        1
    } else if share > usize::from(MAX_AGENT_OPENS) {
        MAX_AGENT_OPENS
    } else {
        share as u16
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum GraceUpdate {
    Clear,
    Preserve,
    Start,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grace_rule(was_enabled, old_seconds, enabled, seconds, has_grace, result)))]
pub fn inactivity_grace(
    was_enabled: bool,
    old_seconds: u64,
    enabled: bool,
    seconds: u64,
    has_grace: bool,
) -> GraceUpdate {
    if !enabled {
        GraceUpdate::Clear
    } else if !was_enabled || old_seconds != seconds || !has_grace {
        GraceUpdate::Start
    } else {
        GraceUpdate::Preserve
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures quota_rule(default, override_limit, public_limit, result)))]
pub fn effective_quota(
    default: u16,
    override_limit: Option<u16>,
    public_limit: Option<u16>,
) -> u16 {
    let configured = override_limit.unwrap_or(default);
    match public_limit {
        Some(ceiling) if ceiling < configured => ceiling,
        _ => configured,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_COMMAND_BYTES: usize = 4_096;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProfileCommandKind {
    SingleLine,
    Multiline,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_command_kind_rule(bytes, result)))]
pub fn classify_profile_command(bytes: &[u8]) -> Option<ProfileCommandKind> {
    if bytes.is_empty() || bytes.len() > MAX_COMMAND_BYTES {
        return None;
    }
    let mut index = 0;
    let mut multiline = false;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            0 < bytes.len() <= MAX_COMMAND_BYTES,
            forall|i: int| 0 <= i < index ==> #[trigger] bytes@[i] != 0,
            multiline <==> exists|i: int| 0 <= i < index && #[trigger] bytes@[i] == b'\n',
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        match bytes[index] {
            0 => return None,
            b'\n' => multiline = true,
            _ => {}
        }
        index += 1;
    }
    Some(if multiline {
        ProfileCommandKind::Multiline
    } else {
        ProfileCommandKind::SingleLine
    })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_command_admission_rule(kind, complete_heredoc, refusal, result)))]
pub fn require_profile_command<E>(
    kind: Option<ProfileCommandKind>,
    complete_heredoc: bool,
    refusal: E,
) -> Result<(), E> {
    match kind {
        Some(ProfileCommandKind::SingleLine) => Ok(()),
        Some(ProfileCommandKind::Multiline) if complete_heredoc => Ok(()),
        _ => Err(refusal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures internal_profile_visibility_rule(internal, private, refusal, result)))]
pub fn require_internal_profile_privacy<E>(
    internal: bool,
    private: bool,
    refusal: E,
) -> Result<(), E> {
    if internal && !private {
        Err(refusal)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_marker_rule(line, result)))]
pub fn first_heredoc_marker(line: &[u8]) -> Option<usize> {
    if line.len() < 2 {
        return None;
    }
    let end = line.len() - 1;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= end,
            end + 1 == line.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] line@[i] != b'<' || line@[i + 1] != b'<',
        decreases end - index,
    ))]
    while index < end {
        if line[index] == b'<' && line[index + 1] == b'<' {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_token_end_rule(declaration, result)))]
pub fn heredoc_token_end(declaration: &[u8]) -> usize {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= declaration.len(),
            forall|i: int| 0 <= i < index ==> !heredoc_ascii_space(#[trigger] declaration@[i]),
        decreases declaration.len() - index,
    ))]
    while index < declaration.len() {
        if matches!(declaration[index], b' ' | b'\t' | b'\n' | b'\x0c' | b'\r') {
            return index;
        }
        index += 1;
    }
    index
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_delimiter_bounds_rule(token, result)))]
pub fn heredoc_delimiter_bounds(token: &[u8]) -> (usize, usize) {
    let length = token.len();
    if length >= 2 && matches!(token[0], b'\'' | b'"') && token[0] == token[length - 1] {
        (1, length - 1)
    } else {
        (0, length)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures heredoc_terminator_rule(line, delimiter, strip_tabs, result)))]
pub fn matches_heredoc_terminator(line: &[u8], delimiter: &[u8], strip_tabs: bool) -> bool {
    if delimiter.is_empty() || delimiter.len() > line.len() {
        return false;
    }
    let prefix_len = line.len() - delimiter.len();
    if strip_tabs {
        if delimiter[0] == b'\t' {
            return false;
        }
    } else if prefix_len != 0 {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix_len,
            prefix_len + delimiter.len() == line.len(),
            !delimiter.is_empty(),
            strip_tabs ==> delimiter@[0] != b'\t',
            !strip_tabs ==> prefix_len == 0,
            forall|i: int| 0 <= i < index ==> #[trigger] line@[i] == b'\t',
        decreases prefix_len - index,
    ))]
    while index < prefix_len {
        if line[index] != b'\t' {
            return false;
        }
        index += 1;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant prefix_len + delimiter.len() == line.len(),
            index <= delimiter.len(),
            !delimiter.is_empty(),
            strip_tabs ==> delimiter@[0] != b'\t',
            !strip_tabs ==> prefix_len == 0,
            forall|i: int| 0 <= i < prefix_len ==> #[trigger] line@[i] == b'\t',
            forall|i: int| 0 <= i < index ==> line@[prefix_len + i] == #[trigger] delimiter@[i],
        decreases delimiter.len() - index,
    ))]
    while index < delimiter.len() {
        if line[prefix_len + index] != delimiter[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HeredocLine<'a> {
    pub text: &'a [u8],
    pub declaration: Option<(&'a [u8], bool)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures complete_heredoc_rule(lines, result)))]
pub fn contains_heredoc_pair(lines: &[HeredocLine<'_>]) -> bool {
    let mut start = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= lines.len(),
            forall|i: int, j: int| 0 <= i < start && i < j < lines.len()
                ==> !(#[trigger] complete_heredoc_pair(lines@, i, j)),
        decreases lines.len() - start,
    ))]
    while start < lines.len() {
        if let Some((delimiter, strip_tabs)) = lines[start].declaration {
            let mut end = start + 1;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant start < end <= lines.len(),
                    lines@[start as int].declaration == Some((delimiter, strip_tabs)),
                    forall|i: int,j: int| 0 <= i < start && i < j < lines.len()
                        ==> !(#[trigger] complete_heredoc_pair(lines@, i, j)),
                    forall|j: int| start < j < end
                        ==> !(#[trigger] complete_heredoc_pair(lines@, start as int, j)),
                decreases lines.len() - end,
            ))]
            while end < lines.len() {
                if matches_heredoc_terminator(lines[end].text, delimiter, strip_tabs) {
                    proof! {
                        assert(complete_heredoc_pair(lines@, start as int, end as int));
                    }
                    return true;
                }
                end += 1;
            }
        }
        start += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_image_rule(value.spec_bytes(), result)))]
pub fn valid_runtime_image(value: &str) -> bool {
    let bytes = value.as_bytes();
    // A nonempty repository name, the eight-byte scheme marker and 64 hex digits.
    if bytes.len() < 73 || bytes.len() > 2_120 {
        return false;
    }
    let name_len = bytes.len() - 72;
    if bytes[name_len] != b'@'
        || bytes[name_len + 1] != b's'
        || bytes[name_len + 2] != b'h'
        || bytes[name_len + 3] != b'a'
        || bytes[name_len + 4] != b'2'
        || bytes[name_len + 5] != b'5'
        || bytes[name_len + 6] != b'6'
        || bytes[name_len + 7] != b':'
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes[name_len - 1].is_ascii_alphanumeric()
    {
        return false;
    }

    proof! {
        let marker = seq![b'@', b's', b'h', b'a', b'2', b'5', b'6', b':'];
        let actual = bytes@.subrange(name_len as int, name_len as int + 8);
        assert(actual =~= marker) by {
            assert forall|i: int| 0 <= i < 8 implies actual[i] == marker[i] by {
                assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5 || i == 6 || i == 7);
            }
        }
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= name_len <= 2048,
            bytes@ == value.spec_bytes(),
            name_len + 72 == bytes.len(),
            index <= name_len,
            runtime_image_header(bytes@, name_len as int),
            forall|i: int| 0 <= i < index ==> image_name_byte(#[trigger] bytes@[i]),
            forall|i: int| 0 < i < index && #[trigger] bytes@[i] == b'/' ==> bytes@[i - 1] != b'/',
        decreases name_len - index,
    ))]
    while index < name_len {
        let byte = bytes[index];
        if !byte.is_ascii_alphanumeric() && !matches!(byte, b'.' | b'_' | b'-' | b'/' | b':') {
            return false;
        }
        if byte == b'/' && index != 0 && bytes[index - 1] == b'/' {
            return false;
        }
        index += 1;
    }

    let mut index = name_len + 8;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= name_len <= 2048,
            bytes@ == value.spec_bytes(),
            name_len + 72 == bytes.len(),
            name_len + 8 <= index <= bytes.len(),
            runtime_image_header(bytes@, name_len as int),
            forall|i: int| 0 <= i < name_len ==> image_name_byte(#[trigger] bytes@[i]),
            forall|i: int| 0 < i < name_len && #[trigger] bytes@[i] == b'/' ==> bytes@[i - 1] != b'/',
            forall|i: int| name_len + 8 <= i < index ==> lowercase_hex(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_digit() && !matches!(byte, b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_visibility_rule(private, disabled, strict, public, result)))]
pub fn repository_visible(private: bool, disabled: bool, strict: bool, public: bool) -> bool {
    !(private || disabled || (strict && !public))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reference_visibility_rule(same_owner, public, retired, inherited, result)))]
pub fn profile_reference_readable(
    same_owner: bool,
    public: bool,
    retired: bool,
    inherited: bool,
) -> bool {
    inherited || (!retired && (same_owner || public))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AvailabilityRefusal {
    Count,
    PublicRequired,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures availability_rule(count, warmup, public, result)))]
pub fn availability_refusal(count: u8, warmup: bool, public: bool) -> Option<AvailabilityRefusal> {
    if count == 0 || count > 5 {
        Some(AvailabilityRefusal::Count)
    } else if warmup && !public {
        Some(AvailabilityRefusal::PublicRequired)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_override_rule(value, default, result)))]
pub fn switch_override(value: Option<bool>, default: bool) -> bool {
    value.unwrap_or(default)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SwitchEntryTransition {
    pub before_override: Option<bool>,
    pub after_override: Option<bool>,
    pub before_effective: bool,
    pub after_effective: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_entry_transition_rule(default, before, after, result)))]
pub fn switch_entry_transition(
    default: bool,
    before: Option<bool>,
    after: Option<bool>,
) -> SwitchEntryTransition {
    SwitchEntryTransition {
        before_override: before,
        after_override: after,
        before_effective: switch_override(before, default),
        after_effective: switch_override(after, default),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_row_uuid_rule(bits, input, canonical, malformed, result)))]
pub fn require_switch_row_uuid<E>(
    bits: u128,
    input: &str,
    canonical: &str,
    malformed: E,
) -> Result<(), E> {
    if bits != 0 && input == canonical {
        Ok(())
    } else {
        Err(malformed)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_switch_version_fields_rule(revision, schema, registry, malformed, result)))]
pub fn stored_switch_version_fields<E>(
    revision: i64,
    schema: i32,
    registry: i32,
    malformed: E,
) -> Result<(i64, u16, u16), E> {
    if revision < 0
        || schema < 0
        || schema > u16::MAX as i32
        || registry < 0
        || registry > u16::MAX as i32
    {
        return Err(malformed);
    }
    Ok((revision, schema as u16, registry as u16))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_row_envelope_rule(identity_matches, committed_at_ms, malformed, result)))]
pub fn require_switch_row_envelope<E>(
    identity_matches: bool,
    committed_at_ms: i64,
    malformed: E,
) -> Result<(), E> {
    if identity_matches && committed_at_ms >= 0 {
        Ok(())
    } else {
        Err(malformed)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_receipt_values_rule(default, before, after, before_effective, after_effective, result)))]
pub fn switch_receipt_values_match(
    default: bool,
    before: Option<bool>,
    after: Option<bool>,
    before_effective: bool,
    after_effective: bool,
) -> bool {
    before_effective == switch_override(before, default)
        && after_effective == switch_override(after, default)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_receipt_diff_rule(count, strictly_ordered, effects_match, malformed, result)))]
pub fn require_switch_receipt_diff<E>(
    count: usize,
    strictly_ordered: bool,
    effects_match: bool,
    malformed: E,
) -> Result<(), E> {
    if count != 0 && strictly_ordered && effects_match {
        Ok(())
    } else {
        Err(malformed)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_receipt_digest_rule(digest, result)))]
pub fn switch_receipt_digest_valid(digest: &[u8]) -> bool {
    if digest.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= digest.len() == 64,
            forall|i: int| 0 <= i < index ==> switch_digest_digit(#[trigger] digest@[i]),
        decreases digest.len() - index,
    ))]
    while index < digest.len() {
        if !digest[index].is_ascii_hexdigit() {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SwitchChangeFacts {
    pub has_set_values: bool,
    pub reset_count: usize,
    pub distinct_reset_count: usize,
    pub has_inactive_keys: bool,
    pub sets_and_resets_same_key: bool,
    pub initializing: bool,
    pub issue: Option<u32>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_change_rule(facts, result)))]
pub fn switch_change_allowed(facts: SwitchChangeFacts) -> bool {
    if !facts.has_set_values && facts.reset_count == 0 {
        return false;
    }
    if facts.has_inactive_keys
        || facts.reset_count != facts.distinct_reset_count
        || facts.sets_and_resets_same_key
    {
        return false;
    }
    !facts.initializing && facts.issue != Some(0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_revision_identity_rule(reference_id, reference_revision, stored_id, stored_revision, result)))]
pub fn profile_revision_identity_matches(
    reference_id: &str,
    reference_revision: u32,
    stored_id: &str,
    stored_revision: u32,
) -> bool {
    reference_id == stored_id && reference_revision == stored_revision
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_reference_digest_rule(actual, expected, result)))]
pub fn check_profile_reference_digest(actual: &str, expected: &str) -> Result<(), &'static str> {
    if actual == expected {
        Ok(())
    } else {
        Err("profile reference digest disagrees")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inherited_profile_evidence_rule(parent, fork, id, revision, result)))]
pub fn inherited_profile_evidence_matches(
    parent: &str,
    fork: Option<(&str, u32)>,
    id: &str,
    revision: u32,
) -> bool {
    if parent == id {
        return true;
    }
    match fork {
        Some((source_id, source_revision)) => source_id == id && source_revision == revision,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_cursor_rule(next, repeated, result)))]
pub fn profile_revision_cursor<T>(
    next: Option<T>,
    repeated: bool,
) -> Result<Option<T>, &'static str> {
    if next.is_some() && repeated {
        Err("profile revision cursor repeated")
    } else {
        Ok(next)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_enabled_rule(enabled, disabled, result)))]
pub fn require_marketplace_enabled<E>(enabled: bool, disabled: E) -> Result<(), E> {
    if enabled {
        Ok(())
    } else {
        Err(disabled)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_trust_rule(owner, consumer, has_effects, digest, confirmed, result)))]
pub fn marketplace_trust<'a>(
    owner: &str,
    consumer: &str,
    has_effects: bool,
    digest: &'a str,
    confirmed: Option<&str>,
) -> Result<Option<&'a str>, &'a str> {
    let exact = match confirmed {
        Some(value) => value == digest,
        None => false,
    };
    match trust_confirmation(owner == consumer, has_effects, exact) {
        Confirmation::Unneeded => Ok(None),
        Confirmation::Accepted => Ok(Some(digest)),
        Confirmation::MissingOrChanged => Err(digest),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
/// Largest safe integer in the JSON client's revision representation.
pub const MAX_OWNER_QUOTA_REVISION: u64 = 9_007_199_254_740_991;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnerQuotaRefusal {
    InvalidOwner,
    InvalidRevision,
    StoreUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_quota_preflight_rule(owner, revision, store, result)))]
pub fn owner_quota_preflight<T>(
    owner: &str,
    revision: Option<u64>,
    store: Option<T>,
) -> Result<T, OwnerQuotaRefusal> {
    if !catalogue_text_valid(owner) {
        return Err(OwnerQuotaRefusal::InvalidOwner);
    }
    if let Some(revision) = revision {
        if revision >= MAX_OWNER_QUOTA_REVISION {
            return Err(OwnerQuotaRefusal::InvalidRevision);
        }
    }
    match store {
        Some(store) => Ok(store),
        None => Err(OwnerQuotaRefusal::StoreUnavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_quota_default_rule(raw, result)))]
pub fn owner_quota_default(raw: u32) -> Result<u16, &'static str> {
    if raw > u16::MAX as u32 {
        Err("Invalid Sandbox limit")
    } else {
        Ok(raw as u16)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OwnerQuotaOperation {
    Read,
    Change { revision: u64, limit: Option<u16> },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_quota_operation_rule(change, result)))]
pub fn owner_quota_operation(change: Option<(u64, Option<u16>)>) -> OwnerQuotaOperation {
    match change {
        Some((revision, limit)) => OwnerQuotaOperation::Change { revision, limit },
        None => OwnerQuotaOperation::Read,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_edit_revision_rule(actual, expected, result)))]
pub fn settings_edit_revision(actual: u64, expected: u64) -> Result<(), (u64, u64)> {
    if actual == expected {
        Ok(())
    } else {
        Err((expected, actual))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_sub_rollout_rule(foundation, feature, result)))]
pub fn budget_sub_rollout_enabled(foundation: bool, feature: bool) -> bool {
    foundation && feature
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PlatformValidationRefusal {
    Concurrency(ConcurrencyRefusal),
    Budget,
    Settings(SettingsRefusal),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures platform_validation_order_rule(concurrency, invalid_budget, settings, result)))]
pub fn platform_validation_order(
    concurrency: Option<ConcurrencyRefusal>,
    invalid_budget: bool,
    settings: Option<SettingsRefusal>,
) -> Option<PlatformValidationRefusal> {
    if let Some(error) = concurrency {
        return Some(PlatformValidationRefusal::Concurrency(error));
    }
    if invalid_budget {
        return Some(PlatformValidationRefusal::Budget);
    }
    Some(PlatformValidationRefusal::Settings(settings?))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures grace_timestamp_rule(parsed, result)))]
pub fn grace_timestamp_admissible(parsed: Option<bool>) -> bool {
    parsed.unwrap_or(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_required_policies_rule(enabled, platform, default_policy, owners, result)))]
pub fn budget_has_required_policies(
    enabled: bool,
    platform: bool,
    default_policy: bool,
    owners: usize,
) -> bool {
    !enabled || platform && (default_policy || owners != 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_model_count_rule(count, result)))]
pub fn budget_model_count_allowed(count: usize) -> bool {
    count <= 64
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_owner_count_rule(count, result)))]
pub fn budget_owner_count_allowed(count: usize) -> bool {
    count <= 1_024
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures id_already_seen_rule(previous, id, result)))]
pub fn id_already_seen(previous: &[&str], id: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= previous.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] previous@[i])@ != id@,
        decreases previous.len() - index,
    ))]
    while index < previous.len() {
        if previous[index] == id {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_ids_rule(ids, result)))]
pub fn catalogue_ids_valid(ids: &[&str]) -> bool {
    if !catalogue_size_allowed(ids.len()) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ids.len() <= MAX_MODELS,
            forall|i: int| 0 <= i < index ==> catalogue_text_rule(#[trigger] ids@[i], true),
            forall|i: int, j: int| #![trigger ids@[i], ids@[j]]
                0 <= i < j < index ==> ids@[i]@ != ids@[j]@,
        decreases ids.len() - index,
    ))]
    while index < ids.len() {
        let prefix = &ids[..index];
        if !catalogue_text_valid(ids[index]) || id_already_seen(prefix, ids[index]) {
            return false;
        }
        proof! {
            assert forall|i: int, j: int| #![trigger ids@[i], ids@[j]]
                0 <= i < j <= index implies ids@[i]@ != ids@[j]@ by {
                if j == index {
                    assert(prefix@[i] == ids@[i]);
                }
            }
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_owner_id_rule(owner, result)))]
pub fn budget_owner_id_valid(owner: &str) -> bool {
    owner.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !character.is_whitespace()))]
        |character: char| !character.is_whitespace(),
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scanner_version_rule(status, pinned, result)))]
pub fn scanner_version_allowed(status: i32, pinned: bool) -> bool {
    status == 0 && pinned
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RangeStart {
    Cursor,
    Before(i64),
    Unbounded,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures range_start_rule(cursor, before, result)))]
pub fn activity_range_start(cursor: Option<i64>, before: Option<i64>) -> RangeStart {
    match (cursor, before) {
        (Some(at), Some(limit)) if at < limit => RangeStart::Cursor,
        (Some(_), None) => RangeStart::Cursor,
        (_, Some(limit)) => RangeStart::Before(limit),
        (None, None) => RangeStart::Unbounded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures skill_id_rule(bytes@, result)))]
pub fn skill_id(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), 1 <= bytes.len() <= 64,
            forall|i: int| 0 <= i < index ==> valid_skill_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_alphanumeric() && byte != b'_' && byte != b'-' {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures first_dot(bytes@, result as int),
))]
pub fn release_separator(bytes: &[u8]) -> usize {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] bytes@[i]) != b'.',
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() && bytes[index] != b'.' {
        index += 1;
    }
    index
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires end <= bytes.len(), start <= end, end - start <= 18,
    ensures canonical_decimal(bytes@.subrange(start as int, end as int), result),
))]
pub fn release_component(bytes: &[u8], start: usize, end: usize) -> Option<u64> {
    if start == end || (end - start > 1 && bytes[start] == b'0') {
        return None;
    }
    let mut value = 0_u64;
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start <= index <= end <= bytes.len(), end - start <= 18,
            start < end, end - start > 1 ==> bytes@[start as int] != b'0',
            value < power_of_ten((index - start) as nat),
            forall|i: int| start <= i < index ==> decimal_digit(#[trigger] bytes@[i]),
            value as int == decimal_value(bytes@.subrange(start as int, index as int)),
        decreases end - index,
    ))]
    while index < end {
        let byte = bytes[index];
        if !byte.is_ascii_digit() {
            proof! {
                let digits = bytes@.subrange(start as int, end as int);
                assert(digits[(index - start) as int] == byte);
                assert(!valid_decimal(digits));
            }
            return None;
        }
        proof! {
            let count = (index - start) as nat;
            reveal_with_fuel(power_of_ten, 19);
            assert(count <= 17);
            assert(count == 0 || count == 1 || count == 2 || count == 3
                || count == 4 || count == 5 || count == 6 || count == 7
                || count == 8 || count == 9 || count == 10 || count == 11
                || count == 12 || count == 13 || count == 14 || count == 15
                || count == 16 || count == 17);
            assert(0 < power_of_ten(count) <= 100_000_000_000_000_000);
            assert(power_of_ten((index + 1 - start) as nat)
                == 10 * power_of_ten((index - start) as nat));
            let prefix = bytes@.subrange(start as int, (index + 1) as int);
            assert(prefix.drop_last() =~= bytes@.subrange(start as int, index as int));
            assert(prefix.last() == bytes@[index as int]);
            assert(decimal_value(prefix) == 10 * decimal_value(prefix.drop_last()) + byte as int - 48);
        }
        value = value * 10 + u64::from(byte - b'0');
        index += 1;
    }
    Some(value)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures release_key_rule(bytes@, result)))]
pub fn release_key(bytes: &[u8]) -> Option<(u64, u64)> {
    if bytes.len() < 3 || bytes.len() > 20 {
        return None;
    }
    let dot = release_separator(bytes);
    proof! {
        assert forall|candidate: int| #[trigger] release_spelling(bytes@, candidate)
            implies candidate == dot by {
            if candidate < dot {
                assert(bytes@[candidate] != b'.');
            } else if dot < candidate {
                let major = bytes@.subrange(0, candidate);
                assert(major[dot as int] == bytes@[dot as int]);
                assert(decimal_digit(major[dot as int]));
            }
        }
    }
    if dot == 0 || dot >= bytes.len() - 1 {
        return None;
    }
    let major = release_component(bytes, 0, dot)?;
    let minor = release_component(bytes, dot + 1, bytes.len())?;
    proof! { assert(release_spelling(bytes@, dot as int)); }
    Some((major, minor))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BoundFields {
    pub millis: i64,
    pub append_action_max: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures range_bound_rule(millis, audit, result)))]
pub fn activity_range_bound(millis: i64, audit: bool) -> BoundFields {
    BoundFields {
        millis,
        append_action_max: audit,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attribution_rule(revision, metadata_revision, result)))]
pub fn attribution_applies(revision: u64, metadata_revision: u64) -> bool {
    revision == metadata_revision
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_settings_revision_rule(revision, result)))]
pub fn stored_settings_revision(revision: i64) -> Option<u64> {
    if revision < 0 {
        None
    } else {
        Some(revision as u64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visitor_cap_rule(opt_in, initial, result)))]
pub fn initial_visitor_cap(opt_in: bool, initial: u32) -> u32 {
    if opt_in {
        2
    } else {
        initial
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures period_rule(start, end, result)))]
pub fn period(start: Option<u64>, end: Option<u64>) -> Option<(u64, u64)> {
    let start = start?;
    let end = end?;
    if start < end {
        Some((start, end))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures spend_levels_rule(cap, warning_percent, stop_percent, reserve, lag, result)))]
pub fn spend_levels(
    cap: u64,
    warning_percent: u8,
    stop_percent: u8,
    reserve: u64,
    lag: u64,
) -> Option<(u64, u64, u64)> {
    proof! {
        assert((cap as int) * (stop_percent as int) <= u128::MAX
            && (cap as int) * (warning_percent as int) <= u128::MAX) by (nonlinear_arith)
            requires 0 <= cap <= u64::MAX,
                0 <= stop_percent <= u8::MAX, 0 <= warning_percent <= u8::MAX;
    }
    let stop = u128::from(cap) * u128::from(stop_percent) / 100;
    if stop > u128::from(u64::MAX) {
        return None;
    }
    let stop = stop as u64;
    let protected = reserve.checked_add(lag)?;
    let disposable = stop.checked_sub(protected)?;
    if disposable == 0 {
        return None;
    }
    let warning = u128::from(cap) * u128::from(warning_percent) / 100;
    if warning > u128::from(u64::MAX) {
        return None;
    }
    Some((warning as u64, stop, disposable))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CatalogueLabel {
    DisplayName,
    ProviderName,
    Id,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_label_text_rule(display, name, result)))]
pub fn catalogue_label_from_text(display: Option<&str>, name: Option<&str>) -> CatalogueLabel {
    let display_valid = match display {
        Some(value) => catalogue_text_valid(value),
        None => false,
    };
    let name_valid = match name {
        Some(value) => catalogue_text_valid(value),
        None => false,
    };
    catalogue_label(display_valid, name_valid)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_label_rule(display, name, result)))]
pub fn catalogue_label(display: bool, name: bool) -> CatalogueLabel {
    if display {
        CatalogueLabel::DisplayName
    } else if name {
        CatalogueLabel::ProviderName
    } else {
        CatalogueLabel::Id
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_CATALOGUE_BODY_BYTES: usize = 1_048_576;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_http_status_rule(status, result)))]
pub fn catalogue_http_status_allowed(status: u16) -> bool {
    status == 200
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_fence_rule(matched, result)))]
pub fn settings_fence_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(notified => ensures
    settings_concurrency_observation_rule(*old(snapshot), *final(snapshot), revision, limits, notified)
))]
pub fn observe_settings_concurrency(
    snapshot: &mut (u64, ConcurrencySettings),
    revision: u64,
    limits: ConcurrencySettings,
) -> bool {
    if revision <= snapshot.0 {
        return false;
    }
    let previous = snapshot.1;
    let notify = previous.ordinary_relay_requests != limits.ordinary_relay_requests
        || previous.file_preview_concurrency != limits.file_preview_concurrency
        || previous.agent_open_concurrency != limits.agent_open_concurrency;
    *snapshot = (revision, limits);
    notify
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_http_length_rule(advertised, result)))]
pub fn catalogue_http_length_allowed(advertised: Option<u64>) -> bool {
    match advertised {
        None => true,
        Some(bytes) => bytes <= MAX_CATALOGUE_BODY_BYTES as u64,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_http_chunk_rule(buffered, incoming, result)))]
pub fn catalogue_http_chunk_allowed(buffered: usize, incoming: usize) -> bool {
    buffered <= MAX_CATALOGUE_BODY_BYTES && incoming <= MAX_CATALOGUE_BODY_BYTES - buffered
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_size_rule(count, result)))]
pub fn catalogue_size_allowed(count: usize) -> bool {
    count <= MAX_MODELS
}

#[allow(clippy::needless_as_bytes)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_text_rule(value, result)))]
pub fn catalogue_text_valid(value: &str) -> bool {
    if value.as_bytes().len() > 256 {
        return false;
    }
    let mut characters = value.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    let last = characters.next_back().unwrap_or(first);
    if first.is_whitespace() || last.is_whitespace() {
        return false;
    }
    let contains_control = value.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == catalogue_control(character)))]
        |character: char| character <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&character),
    );
    !contains_control
}

/// Select IDs in the managed ACP catalogue's text-model namespace.
/// Provider rows are discovered separately. This predicate cannot add a row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_model_rule(id, result)))]
pub fn agent_model(id: &str) -> bool {
    if id == "codex-auto-review" {
        return true;
    }
    let bytes = id.as_bytes();
    proof! {
        if bytes@.len() >= 5 {
            let prefix = bytes@.take(4);
            let gpt = seq![b'g', b'p', b't', b'-'];
            assert(prefix[0] == bytes@[0] && prefix[1] == bytes@[1]
                && prefix[2] == bytes@[2] && prefix[3] == bytes@[3]);
            if bytes@[0] == b'g' && bytes@[1] == b'p' && bytes@[2] == b't' && bytes@[3] == b'-' {
                assert(prefix =~= gpt) by {
                    assert forall|i: int| 0 <= i < 4 implies prefix[i] == gpt[i] by {
                        assert(i == 0 || i == 1 || i == 2 || i == 3);
                    }
                }
            }
        }
    }
    if bytes.len() < 5
        || bytes[0] != b'g'
        || bytes[1] != b'p'
        || bytes[2] != b't'
        || bytes[3] != b'-'
        || !bytes[4].is_ascii_digit()
    {
        return false;
    }
    let mut index = 5;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            id@ != "codex-auto-review"@,
            bytes@ == id.spec_bytes(),
            5 <= index <= bytes.len(),
            bytes@.take(4) =~= seq![b'g', b'p', b't', b'-'],
            decimal_digit(bytes@[4]),
            forall|i: int| 5 <= i < index ==> workspace_name_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_alphanumeric() && byte != b'.' && byte != b'_' && byte != b'-' {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_MODELS: usize = 1000;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_page_limit_rule(limit, result)))]
pub fn profile_page_limit_allowed(limit: u16) -> bool {
    limit != 0 && limit <= 200
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_page_has_next_rule(remaining, limit, result)))]
pub fn profile_page_has_next(remaining: usize, limit: u16) -> bool {
    remaining > usize::from(limit)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures draft_version_rule(stored, expected, proposed, result)))]
pub fn draft_version_allowed(stored: u64, expected: u64, proposed: u64) -> bool {
    let Some(next) = expected.checked_add(1) else {
        return false;
    };
    stored == expected && proposed == next
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_revision_successor_rule(latest, result)))]
pub fn profile_revision_successor(latest: Option<u32>) -> Option<u32> {
    latest.unwrap_or(0).checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_change_id_rule(epoch, operation_id, result)))]
pub fn switch_change_id_allowed(epoch: u128, operation_id: u128) -> bool {
    epoch != 0 && operation_id != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_version_advance_rule(epoch, revision, expected_epoch, expected_revision, conflict, result)))]
pub fn advance_switch_version<E>(
    epoch: u128,
    revision: i64,
    expected_epoch: u128,
    expected_revision: i64,
    conflict: E,
) -> Result<i64, E> {
    if epoch != expected_epoch || revision != expected_revision || revision < 0 {
        return Err(conflict);
    }
    revision.checked_add(1).ok_or(conflict)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_capability_rule(granted, forbidden, result)))]
pub fn require_switch_capability<E>(granted: bool, forbidden: E) -> Result<(), E> {
    if granted {
        Ok(())
    } else {
        Err(forbidden)
    }
}

/// A source is observed only while writes are enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_write_source_rule(platform_source, disabled, result)))]
pub fn admit_switch_write<E>(platform_source: Option<bool>, disabled: E) -> Result<(), E> {
    match platform_source {
        Some(true) => Ok(()),
        _ => Err(disabled),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_read_install_rule(installation, older_revision, result)))]
pub fn switch_read_install_outcome<T, E>(
    installation: Result<T, E>,
    older_revision: bool,
) -> Result<(), E> {
    match installation {
        Ok(_) => Ok(()),
        Err(_) if older_revision => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_read_overrides_rule(versions_match, writes_enabled, stored, result)))]
pub fn switch_read_overrides<T>(
    versions_match: bool,
    writes_enabled: bool,
    stored: T,
) -> (Option<T>, bool) {
    if versions_match {
        (Some(stored), writes_enabled)
    } else {
        (None, false)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_HISTORY_PAGE: u32 = 100;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_history_request_rule(epoch, limit, result)))]
pub fn switch_history_request_allowed(epoch: u128, limit: u32) -> bool {
    epoch != 0 && limit != 0 && limit <= MAX_HISTORY_PAGE
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_history_admission_rule(configure, read_activity, epoch, limit, forbidden, invalid, result)))]
pub fn admit_switch_history<E>(
    configure: bool,
    read_activity: bool,
    epoch: u128,
    limit: u32,
    forbidden: E,
    invalid: E,
) -> Result<(), E> {
    if !configure || !read_activity {
        Err(forbidden)
    } else if !switch_history_request_allowed(epoch, limit) {
        Err(invalid)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PROFILE_NAME_BYTES: usize = 80;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_DESCRIPTION_BYTES: usize = 2_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProfileMetadataRefusal {
    Name,
    Description,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_metadata_rule(blank_name, name_bytes, description_bytes, result)))]
pub fn profile_metadata_refusal(
    blank_name: bool,
    name_bytes: usize,
    description_bytes: usize,
) -> Option<ProfileMetadataRefusal> {
    if blank_name || name_bytes > MAX_PROFILE_NAME_BYTES {
        Some(ProfileMetadataRefusal::Name)
    } else if description_bytes > MAX_DESCRIPTION_BYTES {
        Some(ProfileMetadataRefusal::Description)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_visibility_rule(public, retired, result)))]
pub fn marketplace_visible(public: bool, retired: bool) -> bool {
    public && !retired
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_write_rule(compatible, request_compatible, cloud_compatible, includes_budget, includes_requests, includes_cloud, result)))]
pub fn budget_write_allowed(
    compatible: bool,
    request_compatible: bool,
    cloud_compatible: bool,
    includes_budget: bool,
    includes_requests: bool,
    includes_cloud: bool,
) -> bool {
    (compatible || !includes_budget)
        && ((compatible && request_compatible) || !includes_requests)
        && ((compatible && cloud_compatible) || !includes_cloud)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_write_refusal_rule(compatible, request_compatible, cloud_compatible, includes_budget, includes_requests, includes_cloud, unavailable, result)))]
pub fn admit_budget_write<E>(
    compatible: bool,
    request_compatible: bool,
    cloud_compatible: bool,
    includes_budget: bool,
    includes_requests: bool,
    includes_cloud: bool,
    unavailable: E,
) -> Result<(), E> {
    if budget_write_allowed(
        compatible,
        request_compatible,
        cloud_compatible,
        includes_budget,
        includes_requests,
        includes_cloud,
    ) {
        Ok(())
    } else {
        Err(unavailable)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_name_rule(bytes@, result)))]
pub fn workspace_name(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 64 || !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= index <= bytes.len() <= 64,
            alphanumeric(bytes@[0]),
            forall|i: int| 0 < i < index ==> workspace_name_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !byte.is_ascii_alphanumeric() && byte != b'.' && byte != b'_' && byte != b'-' {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ModelConnection {
    Managed,
    LegacyManaged,
    Subscription,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures model_connection_rule(own_credentials, managed_grant, legacy_grant, result)))]
pub fn model_connection(
    own_credentials: bool,
    managed_grant: bool,
    legacy_grant: bool,
) -> ModelConnection {
    if own_credentials {
        ModelConnection::Subscription
    } else if legacy_grant && !managed_grant {
        ModelConnection::LegacyManaged
    } else {
        ModelConnection::Managed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Confirmation {
    Unneeded,
    Accepted,
    MissingOrChanged,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trust_confirmation_rule(same_owner, has_effects, matching, result)))]
pub fn trust_confirmation(same_owner: bool, has_effects: bool, matching: bool) -> Confirmation {
    if same_owner || !has_effects {
        Confirmation::Unneeded
    } else if matching {
        Confirmation::Accepted
    } else {
        Confirmation::MissingOrChanged
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures change_revision_rule(revision, result)))]
pub fn change_revision(revision: u64) -> u64 {
    revision.saturating_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TriggerPauseAudit {
    pub write: bool,
    pub revision: u64,
    pub status: &'static str,
}

/// Plan the audit and whether the desired trigger state needs a settings write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_pause_audit_rule(current, requested, revision, result)))]
pub fn trigger_pause_audit(current: bool, requested: bool, revision: u64) -> TriggerPauseAudit {
    let write = current != requested;
    TriggerPauseAudit {
        write,
        revision: if write {
            change_revision(revision)
        } else {
            revision
        },
        status: if requested { "paused" } else { "running" },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentContentRefusal {
    Model,
    SkillCount,
    SystemPrompt,
    SkillIdentity,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_content_rule(blank_model, skill_count, prompt_bytes, empty_identity, result)))]
pub fn agent_content_refusal(
    blank_model: bool,
    skill_count: usize,
    prompt_bytes: usize,
    empty_identity: bool,
) -> Option<AgentContentRefusal> {
    use AgentContentRefusal::*;
    if blank_model {
        Some(Model)
    } else if skill_count > 32 {
        Some(SkillCount)
    } else if prompt_bytes > 32 * 1024 {
        Some(SystemPrompt)
    } else if empty_identity {
        Some(SkillIdentity)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SandboxBounds {
    pub min_cpu_millis: u32,
    pub max_cpu_millis: u32,
    pub min_memory_mib: u32,
    pub max_memory_mib: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SandboxCapacity {
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub image_valid: bool,
    pub max_workspaces: u8,
    pub max_agents: u8,
    pub workspace_profiles: usize,
    pub has_unpublished_reference: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SandboxCapacityRefusal {
    Cpu,
    Memory,
    RuntimeImage,
    WorkspaceLimit,
    AgentLimit,
    WorkspaceReference,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_capacity_rule(bounds, capacity, result)))]
pub fn sandbox_capacity_refusal(
    bounds: SandboxBounds,
    capacity: SandboxCapacity,
) -> Option<SandboxCapacityRefusal> {
    use SandboxCapacityRefusal::*;
    if capacity.cpu_millis < bounds.min_cpu_millis || capacity.cpu_millis > bounds.max_cpu_millis {
        Some(Cpu)
    } else if capacity.memory_mib < bounds.min_memory_mib
        || capacity.memory_mib > bounds.max_memory_mib
    {
        Some(Memory)
    } else if !capacity.image_valid {
        Some(RuntimeImage)
    } else if capacity.max_workspaces == 0 || capacity.max_workspaces > 16 {
        Some(WorkspaceLimit)
    } else if capacity.max_agents == 0 || capacity.max_agents > 16 {
        Some(AgentLimit)
    } else if capacity.workspace_profiles > usize::from(capacity.max_workspaces)
        || capacity.has_unpublished_reference
    {
        Some(WorkspaceReference)
    } else {
        None
    }
}

/// Use the grouped relay and preview limits and the independently stored open limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_concurrency_settings_rule(grouped, open_limit, result)))]
pub fn stored_concurrency_settings(
    grouped: ConcurrencySettings,
    open_limit: Option<u16>,
) -> ConcurrencySettings {
    ConcurrencySettings {
        ordinary_relay_requests: grouped.ordinary_relay_requests,
        file_preview_concurrency: grouped.file_preview_concurrency,
        agent_open_concurrency: open_limit,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SettingsWriteRevision {
    pub expected: i64,
    pub attribution_revision: Option<u64>,
    pub upsert: bool,
}

/// Choose the stored revision guard and attribution for a settings write.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_write_revision_rule(expected_revision, has_changes, result)))]
pub fn settings_write_revision(
    expected_revision: u64,
    has_changes: bool,
) -> Option<SettingsWriteRevision> {
    if expected_revision > i64::MAX as u64 {
        return None;
    }
    Some(SettingsWriteRevision {
        expected: expected_revision as i64,
        attribution_revision: if has_changes {
            Some(expected_revision + 1)
        } else {
            None
        },
        upsert: expected_revision == 0,
    })
}

/// Report revision zero when no settings row has been written.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_readback_revision_rule(stored, result)))]
pub fn settings_readback_revision(stored: Option<u64>) -> u64 {
    stored.unwrap_or(0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CatalogueService {
    Public,
    Legacy,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_scope_rule(has_public, has_legacy, result)))]
pub fn catalogue_scope(has_public: bool, has_legacy: bool) -> Option<CatalogueService> {
    if has_public {
        Some(CatalogueService::Public)
    } else if has_legacy {
        Some(CatalogueService::Legacy)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CatalogueExpiryDecision {
    Unmanaged,
    InvalidEvidence,
    Expired,
    Current,
}

/// A clock before the epoch is earlier than every retained expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_credential_expiry_rule(managed, observation, result)))]
pub fn catalogue_credential_expiry_decision(
    managed: bool,
    observation: Option<(u64, Option<u64>)>,
) -> CatalogueExpiryDecision {
    if !managed {
        return CatalogueExpiryDecision::Unmanaged;
    }
    match observation {
        None => CatalogueExpiryDecision::InvalidEvidence,
        Some((expires_at, Some(now))) if now >= expires_at => CatalogueExpiryDecision::Expired,
        Some(_) => CatalogueExpiryDecision::Current,
    }
}

/// Read one extra profile and allow two publication rows for each profile.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_summary_scan_rule(limit, result)))]
pub fn profile_summary_scan_bounds(limit: u16) -> (i64, u32) {
    let source_rows = limit as u32 + 1;
    (source_rows as i64, 3 * source_rows)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SummaryPublicationRow {
    Latest,
    Older,
    Lookahead,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_publication_row_rule(previous, lookahead, result)))]
pub fn summary_publication_row(
    previous: u8,
    lookahead: bool,
) -> Result<(u8, SummaryPublicationRow), &'static str> {
    if previous >= 2 {
        return Err("profile summary revision is outside its source page");
    }
    let action = if lookahead {
        SummaryPublicationRow::Lookahead
    } else if previous == 0 {
        SummaryPublicationRow::Latest
    } else {
        SummaryPublicationRow::Older
    };
    Ok((previous + 1, action))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_publication_source_rule(actual, current, result)))]
pub fn summary_publication_source(
    actual: Option<&str>,
    current: Option<&str>,
) -> Result<(), &'static str> {
    let same = match (actual, current) {
        (Some(actual), Some(current)) => actual == current,
        (None, None) => true,
        _ => false,
    };
    if same {
        Ok(())
    } else {
        Err("profile summary revision has the wrong source")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_revision_order_rule(previous, revision, result)))]
pub fn summary_revision_order(previous: Option<u32>, revision: u32) -> Result<(), &'static str> {
    match previous {
        Some(previous) if previous <= revision => {
            Err("profile summary revisions are not newest first")
        }
        _ => Ok(()),
    }
}

/// Compare profile identifiers by the lexicographic order of their UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_id_before_rule(previous, id, result)))]
pub fn summary_id_before(previous: &[u8], id: &[u8]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= previous.len(),
            index <= id.len(),
            forall|i: int| 0 <= i < index ==> previous@[i] == #[trigger] id@[i],
        decreases previous.len() - index,
    ))]
    while index < previous.len() && index < id.len() {
        if previous[index] != id[index] {
            proof! {
                let left = previous@;
                let right = id@;
                let at = index as int;
                if left[at] < right[at] {
                    assert(0 <= at < left.len() && at < right.len() && left[at] < right[at]
                        && (forall|j: int| 0 <= j < at ==> left[j] == #[trigger] right[j]));
                } else {
                    assert forall|i: int| 0 <= i < left.len() && i < right.len()
                        && #[trigger] left[i] < right[i]
                        implies !(forall|j: int| 0 <= j < i ==> left[j] == #[trigger] right[j]) by {
                        assert(i > at);
                        assert(left[at] != right[at]);
                    }
                }
                assert(lexicographically_before(left, right) == (left[at] < right[at]));
            }
            return previous[index] < id[index];
        }
        index += 1;
    }
    proof! {
        let left = previous@;
        let right = id@;
        assert forall|i: int| 0 <= i < left.len() && i < right.len() implies
            left[i] == #[trigger] right[i] by {
            assert(i < index);
        }
        assert(lexicographically_before(left, right) == (left.len() < right.len()));
    }
    previous.len() < id.len()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_profile_row_rule(count, limit, actual_owner, owner, result)))]
pub fn summary_profile_row(
    count: usize,
    limit: u16,
    actual_owner: Option<&str>,
    owner: &str,
) -> Result<(), &'static str> {
    if profile_page_has_next(count, limit) {
        return Err("profile summary is outside its owner page");
    }
    match actual_owner {
        Some(actual_owner) if actual_owner == owner => {}
        _ => return Err("profile summary is outside its owner page"),
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures summary_page_end_rule(items@, ids@, limit, &result)))]
pub fn summary_page_end<T>(
    mut items: Vec<T>,
    mut ids: Vec<String>,
    limit: u16,
) -> (Vec<T>, Option<String>) {
    let cursor = if profile_page_has_next(items.len(), limit) {
        items.pop();
        ids.pop();
        ids.pop()
    } else {
        None
    };
    (items, cursor)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_write_match_rule(matched, result)))]
pub fn retirement_write_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_readback_rule(retired_profile_exists, not_found, result)))]
pub fn confirm_retirement_readback<E>(retired_profile_exists: bool, not_found: E) -> Result<(), E> {
    if retired_profile_exists {
        Ok(())
    } else {
        Err(not_found)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_revision_lookup_key_rule(profile_id, revision, result)))]
pub fn profile_revision_lookup_key(profile_id: &str, revision: u32) -> (&str, i64) {
    (profile_id, i64::from(revision))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_publication_initial_guard_rule(initial_only, result)))]
pub fn profile_publication_initial_guard(initial_only: bool) -> Option<i64> {
    if initial_only {
        Some(0)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_publication_miss_rule(exists, conflict, not_found, result)))]
pub fn profile_publication_miss<E>(exists: bool, conflict: E, not_found: E) -> E {
    if exists {
        conflict
    } else {
        not_found
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_publication_revision_rule(revision, result)))]
pub fn profile_publication_revision(revision: u64) -> Option<u32> {
    if revision <= u32::MAX as u64 {
        Some(revision as u32)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProfileListingPlan<'a> {
    pub owner: Option<&'a str>,
    pub cursor: Option<&'a str>,
    pub public_visibility: Option<&'static str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_listing_plan_rule(owner, public_only, cursor, &result)))]
pub fn profile_listing_plan<'a>(
    owner: Option<&'a str>,
    public_only: bool,
    cursor: Option<&'a str>,
) -> ProfileListingPlan<'a> {
    ProfileListingPlan {
        owner,
        cursor,
        public_visibility: if public_only { Some("public") } else { None },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revision_page_profile_rule(profile_found, missing, result)))]
pub fn require_profile_for_revision_page<E>(profile_found: bool, missing: E) -> Result<(), E> {
    if profile_found {
        Ok(())
    } else {
        Err(missing)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_page_trim_rule(rows@, limit, &result)))]
pub fn trim_profile_page<T>(mut rows: Vec<T>, limit: u16) -> (Vec<T>, Option<usize>) {
    let cursor = if profile_page_has_next(rows.len(), limit) {
        rows.pop();
        rows.len().checked_sub(1)
    } else {
        None
    };
    (rows, cursor)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProfileRetryPause {
    Immediate,
    Yield,
    SleepMillis(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_retry_pause_rule(attempt, initial, result)))]
pub fn profile_retry_pause(attempt: usize, initial: bool) -> ProfileRetryPause {
    if attempt == 0 {
        return ProfileRetryPause::Immediate;
    }
    if !initial {
        return ProfileRetryPause::Yield;
    }
    let millis = match attempt {
        1 => 10,
        2 => 20,
        3 => 40,
        4 => 80,
        _ => 160,
    };
    ProfileRetryPause::SleepMillis(millis)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_retirable_profile_rule(id, default_id, protected, result)))]
pub fn operator_retirable_profile<E>(id: &str, default_id: &str, protected: E) -> Result<(), E> {
    if id == default_id {
        Err(protected)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperatorRetirementWrite<T> {
    Updated(T),
    ReadExisting,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_retirement_write_rule(updated, result)))]
pub fn operator_retirement_write<T>(updated: Option<T>) -> OperatorRetirementWrite<T> {
    match updated {
        Some(row) => OperatorRetirementWrite::Updated(row),
        None => OperatorRetirementWrite::ReadExisting,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_retirement_evidence_rule(readback, retired, conflict, result)))]
pub fn operator_retirement_evidence<E>(
    readback: bool,
    retired: bool,
    conflict: E,
) -> Result<(), E> {
    if readback && !retired {
        Err(conflict)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_profile_visibility_rule(public, result)))]
pub fn operator_profile_visibility(public: Option<bool>) -> Option<&'static str> {
    match public {
        Some(true) => Some("public"),
        Some(false) => Some("private"),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_inventory_kind_rule(filter, kind, result)))]
pub fn operator_inventory_includes_kind(filter: Option<&str>, kind: &str) -> bool {
    match filter {
        Some(filter) => filter == kind,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operator_inventory_window_rule(count, limit, result)))]
pub fn operator_inventory_window(count: usize, limit: u16) -> (usize, Option<usize>) {
    let cap = usize::from(limit);
    if profile_page_has_next(count, limit) {
        (cap, cap.checked_sub(1))
    } else {
        (count, None)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_draft_write_rule(expected, proposed, retired, result)))]
pub fn profile_draft_write_allowed(expected: u64, proposed: u64, retired: bool) -> bool {
    draft_version_allowed(expected, expected, proposed) && !retired
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_draft_availability_rule(kind, warmup, result)))]
pub fn profile_draft_availability(kind: &str, warmup: bool) -> (bool, bool) {
    let sandbox = kind == "sandbox";
    (sandbox, sandbox && warmup)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RetainedProfileKind {
    Agent,
    Workspace,
    Sandbox,
}

/// A retained profile requires both persisted flags, a fence date and a recognized kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_profile_kind_rule(retained, fenced, has_fence_date, kind, result)))]
pub fn retained_profile_kind(
    retained: Option<bool>,
    fenced: Option<bool>,
    has_fence_date: bool,
    kind: Option<&str>,
) -> Option<RetainedProfileKind> {
    if !matches!(retained, Some(true)) || !matches!(fenced, Some(true)) || !has_fence_date {
        return None;
    }
    proof! {
        reveal_strlit("agent");
        reveal_strlit("workspace");
        reveal_strlit("sandbox");
    }
    let kind = kind?;
    if kind == "agent" {
        Some(RetainedProfileKind::Agent)
    } else if kind == "workspace" {
        Some(RetainedProfileKind::Workspace)
    } else if kind == "sandbox" {
        Some(RetainedProfileKind::Sandbox)
    } else {
        None
    }
}

/// Both copies of a redacted field must contain the canonical value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_profile_field_rule(row, record, canonical, result)))]
pub fn retained_profile_field_matches(
    row: Option<&str>,
    record: Option<&str>,
    canonical: &str,
) -> bool {
    matches!(row, Some(value) if value == canonical)
        && matches!(record, Some(value) if value == canonical)
}

/// A tombstone drops draft and fork data, preserves the retirement stamp,
/// and compares only nonempty identifiers across the two representations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_profile_record_rule(has_draft, has_fork, retired_at, recorded_retired_at, row_id, record_id, result)))]
pub fn retained_profile_record_allowed(
    has_draft: bool,
    has_fork: bool,
    retired_at: &str,
    recorded_retired_at: Option<&str>,
    row_id: Option<&str>,
    record_id: Option<&str>,
) -> bool {
    if has_draft || has_fork || !matches!(recorded_retired_at, Some(stamp) if stamp == retired_at) {
        return false;
    }
    row_id.unwrap_or("") == record_id.unwrap_or("")
}

/// An immutable revision has matching query mirrors and the digest of its decoded content.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_revision_row_rule(row_id, row_revision, id, revision, digest, stored_digest, result)))]
pub fn profile_revision_row_matches(
    row_id: Option<&str>,
    row_revision: Option<i64>,
    id: &str,
    revision: u32,
    digest: &str,
    stored_digest: &str,
) -> bool {
    matches!(row_id, Some(row) if row == id)
        && row_revision == Some(i64::from(revision))
        && digest == stored_digest
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProfileQueryValue<'a> {
    Text(&'a str),
    Int64(i64),
    Null,
}

/// Every query field must agree with the corresponding decoded aggregate value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_query_fields_rule(fields@, result)))]
pub fn profile_query_fields_match(
    fields: &[(Option<ProfileQueryValue<'_>>, ProfileQueryValue<'_>)],
) -> bool {
    use ProfileQueryValue::{Int64, Null, Text};

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] profile_query_pair_matches(fields@[i]),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        let (stored, expected) = fields[index];
        let matches = match (stored, expected) {
            (Some(Text(stored)), Text(expected)) => stored == expected,
            (Some(Int64(stored)), Int64(expected)) => stored == expected,
            (Some(Null), Null) => true,
            _ => false,
        };
        proof! { assert(matches == profile_query_pair_matches(fields@[index as int])); }
        if !matches {
            return false;
        }
        index += 1;
    }
    true
}

/// The stored draft state required for the requested write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InitialProfileWrite<'a> {
    CreateDraft,
    Publish { retired: bool, visibility: &'a str },
}

/// A new draft starts at revision one without a fork. Initial publication
/// also requires private visibility and no retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_profile_write_rule(version, forked, write, conflict, result)))]
pub fn require_initial_profile_write<E>(
    version: u64,
    forked: bool,
    write: InitialProfileWrite<'_>,
    conflict: E,
) -> Result<(), E> {
    if version != 1 || forked {
        return Err(conflict);
    }
    match write {
        InitialProfileWrite::CreateDraft => Ok(()),
        InitialProfileWrite::Publish {
            retired,
            visibility,
        } => {
            if !retired && visibility == "private" {
                Ok(())
            } else {
                Err(conflict)
            }
        }
    }
}

/// Record a workspace name once, preserving the previously checked names in order.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures workspace_publication_name_rule(old(names)@, name, final(names)@, accepted)))]
pub fn record_workspace_publication_name(names: &mut Vec<String>, name: String) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] names@[i])@ != name@,
        decreases names.len() - index,
    ))]
    while index < names.len() {
        if names[index].as_str() == name.as_str() {
            return false;
        }
        index += 1;
    }
    names.push(name);
    true
}

/// An explicitly requested profile pin digest must match the stored digest.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures profile_pin_digest_rule(expected, observed, matches)))]
pub fn profile_pin_digest_matches(expected: Option<&str>, observed: &str) -> bool {
    match expected {
        Some(expected) => expected == observed,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedAvailabilityAction {
    Corrupt,
    KeepAlive,
    Fence,
}

/// Read keep-alive only for the exact retained Sandbox identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_availability_rule(expected, observed, keep, result)))]
pub fn retained_availability_action(
    expected: (&str, &str, &str),
    observed: (Option<&str>, Option<&str>, Option<&str>),
    keep: Option<bool>,
) -> RetainedAvailabilityAction {
    use RetainedAvailabilityAction::*;
    if observed.0 != Some(expected.0)
        || observed.1 != Some(expected.1)
        || observed.2 != Some(expected.2)
    {
        return Corrupt;
    }
    match keep {
        None => Corrupt,
        Some(true) => KeepAlive,
        Some(false) => Fence,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SwitchActivityFollowup {
    Complete,
    Confirm,
    Refuse,
}

/// Select the next effect from the insert receipt. A duplicate refusal needs a readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures switch_activity_followup_rule(duplicate_error, result)))]
pub fn switch_activity_followup(duplicate_error: Option<bool>) -> SwitchActivityFollowup {
    match duplicate_error {
        None => SwitchActivityFollowup::Complete,
        Some(true) => SwitchActivityFollowup::Confirm,
        Some(false) => SwitchActivityFollowup::Refuse,
    }
}

/// The retained aggregate that may supply a prepared Agent's initial revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owned_initial_agent_rule(expected, owner, internal, visibility, retired, result)))]
pub fn owned_initial_agent_allowed(
    expected: &str,
    owner: &str,
    internal: bool,
    visibility: &str,
    retired: bool,
) -> bool {
    proof! { reveal_strlit("private"); }
    expected == owner && internal && visibility == "private" && !retired
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AgentProfileContentView<'a> {
    pub isolated: bool,
    pub model: Option<&'a str>,
    pub effort: u8,
    pub permission: u8,
    pub skills: &'a [(u8, &'a str, Option<&'a str>)],
    pub prompt: &'a str,
}

/// Match the exact prepared content, including the order and version of each skill.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_profile_content_match_rule(expected, observed, result)))]
pub fn agent_profile_content_matches(
    expected: AgentProfileContentView<'_>,
    observed: AgentProfileContentView<'_>,
) -> bool {
    if expected.isolated != observed.isolated
        || expected.model.is_some() != observed.model.is_some()
        || expected.model.unwrap_or("") != observed.model.unwrap_or("")
        || expected.effort != observed.effort
        || expected.permission != observed.permission
        || expected.prompt != observed.prompt
        || expected.skills.len() != observed.skills.len()
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= expected.skills.len(),
            expected.skills.len() == observed.skills.len(),
            expected.isolated == observed.isolated, profile_text_view(expected.model) == profile_text_view(observed.model),
            expected.effort == observed.effort, expected.permission == observed.permission,
            expected.prompt@ == observed.prompt@,
            forall|i: int| 0 <= i < index ==> skill_view_matches(#[trigger] expected.skills@[i], observed.skills@[i]),
        decreases expected.skills.len() - index,
    ))]
    while index < expected.skills.len() {
        let (source, id, version) = expected.skills[index];
        let (seen_source, seen_id, seen_version) = observed.skills[index];
        if source != seen_source
            || id != seen_id
            || version.is_some() != seen_version.is_some()
            || version.unwrap_or("") != seen_version.unwrap_or("")
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PinnedAgentRosterStep {
    Build(u16),
    Complete,
    Refuse,
}

/// Build exactly the next representable slot and finish only at the declared length.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pinned_agent_roster_step_rule(completed, declared, resolved, result)))]
pub fn pinned_agent_roster_step(
    completed: usize,
    declared: usize,
    resolved: usize,
) -> PinnedAgentRosterStep {
    if completed < resolved && completed <= u16::MAX as usize {
        return PinnedAgentRosterStep::Build(completed as u16);
    }
    if completed == resolved && completed == declared {
        PinnedAgentRosterStep::Complete
    } else {
        PinnedAgentRosterStep::Refuse
    }
}

/// Admit exactly verified pins and retain the driver refusal when their read failed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures draft_pin_admission_gate_rule(admission, result)))]
pub fn draft_pin_admission_gate<E>(admission: Result<bool, E>) -> Result<(), Option<E>> {
    match admission {
        Ok(true) => Ok(()),
        Ok(false) => Err(None),
        Err(error) => Err(Some(error)),
    }
}

// MongoDB Server Error Codes lists WriteConflict as 112.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const DRAFT_WRITE_CONFLICT: i32 = 112;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures draft_transaction_conflict_rule(unknown_commit, code, result)))]
pub fn draft_transaction_conflict(unknown_commit: bool, code: Option<i32>) -> bool {
    unknown_commit || code == Some(DRAFT_WRITE_CONFLICT)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DraftPinRead {
    Refuse,
    Validate,
    ReadRevision,
    Unresolved,
}

/// A fenced aggregate always refuses. A required pin always needs validation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures draft_pin_read_rule(fence, required, exact_revision, result)))]
pub fn draft_pin_read(
    fence: Option<Option<bool>>,
    required: bool,
    exact_revision: Option<bool>,
) -> DraftPinRead {
    if fence == Some(Some(true)) {
        return DraftPinRead::Refuse;
    }
    if required {
        return DraftPinRead::Validate;
    }
    if fence.is_none() {
        return DraftPinRead::Unresolved;
    }
    match exact_revision {
        None => DraftPinRead::ReadRevision,
        Some(true) => DraftPinRead::Validate,
        Some(false) => DraftPinRead::Unresolved,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum SettingsWriteFollowup<T, E> {
    Decode(T),
    ReadConflict,
    ReferenceUnavailable,
    Unavailable(E),
}

/// Determine the next effect and carry its original after-image or driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures settings_write_followup_rule(evidence, result)))]
pub fn settings_write_followup<T, E>(
    evidence: Result<Option<T>, Option<(bool, E)>>,
) -> SettingsWriteFollowup<T, E> {
    match evidence {
        Ok(Some(row)) => SettingsWriteFollowup::Decode(row),
        Ok(None) | Err(Some((true, _))) => SettingsWriteFollowup::ReadConflict,
        Err(None) => SettingsWriteFollowup::ReferenceUnavailable,
        Err(Some((false, error))) => SettingsWriteFollowup::Unavailable(error),
    }
}

/// Retain the aggregate guard before the revision guard for the exact source kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_fork_guard_rule(kind, result)))]
pub fn marketplace_fork_guard_collections(
    kind: crate::profiles::MarketplaceKind,
) -> (&'static str, &'static str) {
    use crate::profiles::MarketplaceKind::*;
    proof! {
        reveal_strlit("agent_profiles");
        reveal_strlit("agent_profile_revisions");
        reveal_strlit("workspace_profiles");
        reveal_strlit("workspace_profile_revisions");
        reveal_strlit("sandbox_profiles");
        reveal_strlit("sandbox_profile_revisions");
    }
    match kind {
        Agent => ("agent_profiles", "agent_profile_revisions"),
        Workspace => ("workspace_profiles", "workspace_profile_revisions"),
        Sandbox => ("sandbox_profiles", "sandbox_profile_revisions"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InactivityFenceAction<R> {
    Refuse(R),
    Fence(u64),
}

/// Fence the observed settings revision only after policy acceptance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inactivity_fence_rule(observed, missing, result)))]
pub fn inactivity_fence_action<R>(
    observed: Option<(u64, Option<R>)>,
    missing: R,
) -> InactivityFenceAction<R> {
    match observed {
        None => InactivityFenceAction::Refuse(missing),
        Some((_, Some(refusal))) => InactivityFenceAction::Refuse(refusal),
        Some((revision, None)) => InactivityFenceAction::Fence(revision),
    }
}

/// A positive binding observation supplies legacy keep-alive without the catalogue.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_keeps_alive_rule(observed, result)))]
pub fn binding_keeps_alive(observed: Option<bool>) -> bool {
    matches!(observed, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CatalogueKeepAlive {
    KeepAlive,
    ReadRetained,
    Fence,
}

/// When the binding has not granted keep-alive, interpret the current Profile row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures catalogue_keep_alive_rule(stored, result)))]
pub fn catalogue_keep_alive(stored: Option<bool>) -> CatalogueKeepAlive {
    match stored {
        Some(true) => CatalogueKeepAlive::KeepAlive,
        None => CatalogueKeepAlive::ReadRetained,
        Some(false) => CatalogueKeepAlive::Fence,
    }
}

/// Authoring descriptions keep the original UTF-8 byte budget and may not contain NUL.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures authoring_description_rule(description, result)))]
pub fn valid_authoring_description(description: Option<&[u8]>) -> bool {
    let Some(bytes) = description else {
        return true;
    };
    if bytes.len() > 6_144 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant description == Some(bytes), index <= bytes.len(), bytes.len() <= 6_144,
            forall|i: int| 0 <= i < index ==> (#[trigger] bytes@[i]) != 0,
        decreases bytes.len() - index,
    ))]
    while index < bytes.len() {
        if bytes[index] == 0 {
            proof! {
                assert(bytes@[index as int] == 0);
                assert(!(forall|i: int| 0 <= i < bytes@.len() ==> (#[trigger] bytes@[i]) != 0));
            }
            return false;
        }
        index += 1;
    }
    true
}

/// Binding-owned synthetic revisions always start at one with their original kind prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_profile_key_rule(kind, digest, &result)))]
pub fn binding_profile_key(kind: RetainedProfileKind, digest: &str) -> (String, u32) {
    let prefix = match kind {
        RetainedProfileKind::Agent => "agp_",
        RetainedProfileKind::Workspace => "wkp_",
        RetainedProfileKind::Sandbox => "sbp_",
    };
    proof! {
        reveal_strlit("agp_");
        reveal_strlit("wkp_");
        reveal_strlit("sbp_");
    }
    let mut id = String::new();
    id.push_str(prefix);
    id.push_str(digest);
    (id, 1)
}

/// Workspace and Sandbox revisions require the corresponding retained profile content.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_bound_profile(content, missing, result)))]
pub fn require_bound_profile<T, E>(content: Option<T>, missing: E) -> Result<T, E> {
    match content {
        Some(content) => Ok(content),
        None => Err(missing),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BotProfilePin<'a> {
    Sandbox((&'a str, u32, &'a str)),
    Workspace((&'a str, u32, &'a str)),
    Agent((&'a str, u32, &'a str)),
}

/// Inherited Sandbox and Workspace reads precede the declared Agent pin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_profile_pin_order(sandbox, workspace, agent, result@)))]
pub fn bot_profile_pins<'a>(
    sandbox: (&'a str, u32, &'a str),
    workspace: (&'a str, u32, &'a str),
    agent: (&'a str, u32, &'a str),
) -> [BotProfilePin<'a>; 3] {
    [
        BotProfilePin::Sandbox(sandbox),
        BotProfilePin::Workspace(workspace),
        BotProfilePin::Agent(agent),
    ]
}

/// Budget timezone lookup accepts names up to 128 original UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_timezone_name_rule(name@, result)))]
pub fn budget_timezone_name_allowed(name: &[u8]) -> bool {
    name.len() <= 128
}

/// Days before the accounting epoch have no unsigned day index.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_day_offset_rule(day, epoch, result)))]
pub fn budget_day_offset(day: i32, epoch: i32) -> Option<u64> {
    if day < epoch {
        None
    } else {
        Some((i64::from(day) - i64::from(epoch)) as u64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BudgetResetAction<T> {
    At(T),
    ReadTransition(T),
}

/// A missing midnight uses the next transition. Otherwise use the earlier timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_reset_plan_rule(gap, earlier, result)))]
pub fn budget_reset_plan<T>(gap: bool, earlier: T) -> BudgetResetAction<T> {
    if gap {
        BudgetResetAction::ReadTransition(earlier)
    } else {
        BudgetResetAction::At(earlier)
    }
}

/// Return the first occurrence of the exact configured owner ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures configured_owner_rule(owners, owner, result)))]
pub fn configured_owner_index(owners: &[&str], owner: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] owners@[i])@ != owner@,
        decreases owners.len() - index,
    ))]
    while index < owners.len() {
        if owners[index] == owner {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetPolicyEntry {
    Model,
    Owner,
}

/// Owner policy names must be nonblank, and neither sequence permits a repeated exact identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_policy_entry_rule(kind, prior, id, result)))]
pub fn budget_policy_entry_allowed(kind: BudgetPolicyEntry, prior: &[&str], id: &str) -> bool {
    if matches!(kind, BudgetPolicyEntry::Owner) && !budget_owner_id_valid(id) {
        return false;
    }
    !id_already_seen(prior, id)
}

/// Preserve the first admission error before valuing any request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_budget_quote_rule(model, owner, result)))]
pub fn admitted_budget_quote(
    model: Result<(), crate::budget::BudgetError>,
    owner: Option<Result<(), crate::budget::BudgetError>>,
) -> Result<(), crate::budget::BudgetError> {
    model?;
    owner.unwrap_or(Err(crate::budget::BudgetError::InvalidPolicy))
}

/// The Serde unit variant uses the historical ordinal and exact machine spelling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_error_wire_fields_rule(error, result)))]
pub fn budget_error_wire_fields(error: crate::budget::BudgetError) -> (u32, &'static str) {
    use crate::budget::BudgetError::*;
    proof! {
        reveal_strlit("owner_exhausted");
        reveal_strlit("turn_exhausted");
        reveal_strlit("unavailable");
        reveal_strlit("invalid_policy");
        reveal_strlit("platform_exhausted");
    }
    match error {
        OwnerExhausted => (0, "owner_exhausted"),
        TurnExhausted => (1, "turn_exhausted"),
        Unavailable => (2, "unavailable"),
        InvalidPolicy => (3, "invalid_policy"),
        PlatformExhausted => (4, "platform_exhausted"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures budget_error_from_wire_index_rule(index, result)))]
pub fn budget_error_from_wire_index(index: u32) -> Option<crate::budget::BudgetError> {
    use crate::budget::BudgetError::*;
    match index {
        0 => Some(OwnerExhausted),
        1 => Some(TurnExhausted),
        2 => Some(Unavailable),
        3 => Some(InvalidPolicy),
        4 => Some(PlatformExhausted),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketplaceRevisionRefusal {
    Overflow,
    Discontinuity,
}

/// A Marketplace profile needs a published revision before scanning its history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_publication_scan_rule(expected, result)))]
pub fn marketplace_publication_scan_allowed(expected: u32) -> bool {
    expected != 0
}

/// Continue at the exact next revision, refusing overflow before discontinuity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_revision_step_rule(seen, observed, result)))]
pub fn marketplace_revision_step(
    seen: u32,
    observed: u32,
) -> Result<u32, MarketplaceRevisionRefusal> {
    let next = seen
        .checked_add(1)
        .ok_or(MarketplaceRevisionRefusal::Overflow)?;
    if next != observed {
        return Err(MarketplaceRevisionRefusal::Discontinuity);
    }
    Ok(next)
}

/// The scanned revision count and latest publication timestamp must match the aggregate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_publication_matches_rule(expected, seen, expected_at, latest_at, result)))]
pub fn marketplace_publication_matches(
    expected: u32,
    seen: u32,
    expected_at: Option<&str>,
    latest_at: Option<&str>,
) -> bool {
    if expected != seen {
        return false;
    }
    match (expected_at, latest_at) {
        (Some(expected_at), Some(latest_at)) => expected_at == latest_at,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarketplaceVisibilityPlan {
    Refuse,
    ScanBeforeWrite,
    WriteWithWarmupDisabled,
    Write,
}

/// Internal profiles remain hidden, and publishing requires the revision scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_visibility_plan_rule(internal, kind, requested, result)))]
pub fn marketplace_visibility_plan(
    internal: bool,
    kind: crate::profiles::MarketplaceKind,
    requested: &str,
) -> MarketplaceVisibilityPlan {
    use crate::profiles::MarketplaceKind;
    proof! { reveal_strlit("public"); }
    if internal {
        MarketplaceVisibilityPlan::Refuse
    } else if requested == "public" {
        MarketplaceVisibilityPlan::ScanBeforeWrite
    } else if matches!(kind, MarketplaceKind::Sandbox) {
        MarketplaceVisibilityPlan::WriteWithWarmupDisabled
    } else {
        MarketplaceVisibilityPlan::Write
    }
}

/// Undisclosed internal, private, and retired profiles never form a public summary.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_public_row_rule(internal, visibility, retired, result)))]
pub fn marketplace_public_row_visible(internal: bool, visibility: &str, retired: bool) -> bool {
    proof! { reveal_strlit("public"); }
    !internal && visibility == "public" && !retired
}

/// A publication timestamp is required for a nonzero revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_publication_metadata_rule(revision, published_at, result)))]
pub fn marketplace_publication_metadata_matches(revision: u32, published_at: Option<&str>) -> bool {
    (revision == 0) == published_at.is_none()
}

/// The returned revision must have the timestamp declared by its aggregate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_publication_timestamp_rule(declared, observed, result)))]
pub fn marketplace_publication_timestamp_matches(declared: Option<&str>, observed: &str) -> bool {
    match declared {
        Some(timestamp) => timestamp == observed,
        None => false,
    }
}

/// Use a directory label when one exists, otherwise retain the two public fallbacks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_author_display_rule(label, owner, system_owner, result)))]
pub fn marketplace_author_display<'a>(
    label: Option<&'a str>,
    owner: &str,
    system_owner: &str,
) -> &'a str {
    proof! {
        reveal_strlit("CMA");
        reveal_strlit("Author unavailable");
    }
    if let Some(label) = label {
        label
    } else if owner == system_owner {
        "CMA"
    } else {
        "Author unavailable"
    }
}

/// Select the exact visible Profile address and public query values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_public_lookup_rule(id, result)))]
pub fn marketplace_public_lookup_values(id: &str) -> (&str, &'static str, bool) {
    proof! { reveal_strlit("public"); }
    (id, "public", true)
}

/// Preserve the distinct Profile and owner addresses in an owned lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_owned_lookup_rule(id, owner, result)))]
pub fn marketplace_owned_lookup_values<'a>(id: &'a str, owner: &'a str) -> (&'a str, &'a str) {
    (id, owner)
}

/// The aggregate and immutable revision must be of the same Profile kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_fork_dispatch_rule(profile, revision, result)))]
pub fn marketplace_fork_dispatch(
    profile: crate::profiles::MarketplaceKind,
    revision: crate::profiles::MarketplaceKind,
) -> Option<crate::profiles::MarketplaceKind> {
    use crate::profiles::MarketplaceKind::{Agent, Sandbox, Workspace};
    match (profile, revision) {
        (Agent, Agent) => Some(Agent),
        (Workspace, Workspace) => Some(Workspace),
        (Sandbox, Sandbox) => Some(Sandbox),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MarketplaceForkGuardValues<'a> {
    pub id: &'a str,
    pub revision: i64,
    pub schema: i64,
    pub visibility: &'static str,
    pub internal: bool,
    pub erasure_fenced: bool,
}

/// Preserve the source address and use the public and unfenced Profile predicates.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_fork_guard_values_rule(id, revision, schema, &result)))]
pub fn marketplace_fork_guard_values(
    id: &str,
    revision: u32,
    schema: i64,
) -> MarketplaceForkGuardValues<'_> {
    proof! { reveal_strlit("public"); }
    MarketplaceForkGuardValues {
        id,
        revision: i64::from(revision),
        schema,
        visibility: "public",
        internal: true,
        erasure_fenced: true,
    }
}

/// Identity, initial state and inherited content of a Marketplace fork.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MarketplaceForkInitialValues<I, O, D> {
    pub id: I,
    pub owner: O,
    pub description: String,
    pub visibility: crate::profiles::ProfileVisibility,
    pub forked_from: Option<(I, u32)>,
    pub uses_count: u64,
    pub draft: D,
    pub draft_version: u64,
    pub internal: bool,
    pub retired_at: Option<String>,
}

/// Preserve the new owner and immutable source provenance on a private fork.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    marketplace_fork_initial_values_rule(id, owner, source_id, revision, description, draft, &result)
))]
pub fn marketplace_fork_initial_values<I, O, D>(
    id: I,
    owner: O,
    source_id: I,
    revision: u32,
    description: String,
    draft: D,
) -> MarketplaceForkInitialValues<I, O, D> {
    use crate::profiles::ProfileVisibility;
    MarketplaceForkInitialValues {
        id,
        owner,
        description,
        visibility: ProfileVisibility::Private,
        forked_from: Some((source_id, revision)),
        uses_count: 0,
        draft,
        draft_version: 1,
        internal: false,
        retired_at: None,
    }
}

/// Select the original aggregate and revision pair for the locator kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    marketplace_collection_pair_rule(kind, agent, workspace, sandbox, result)
))]
pub fn marketplace_collection_pair<T>(
    kind: crate::profiles::MarketplaceKind,
    agent: [T; 2],
    workspace: [T; 2],
    sandbox: [T; 2],
) -> [T; 2] {
    use crate::profiles::MarketplaceKind::{Agent, Sandbox, Workspace};
    match kind {
        Agent => agent,
        Workspace => workspace,
        Sandbox => sandbox,
    }
}

/// Bind both guard documents and their order to the source kind.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    marketplace_fork_ordered_guards_rule(kind, aggregate, revision, result)
))]
pub fn marketplace_fork_ordered_guards<D>(
    kind: crate::profiles::MarketplaceKind,
    aggregate: D,
    revision: D,
) -> [(&'static str, D); 2] {
    let (aggregate_collection, revision_collection) = marketplace_fork_guard_collections(kind);
    [
        (aggregate_collection, aggregate),
        (revision_collection, revision),
    ]
}

/// The stored revision coordinates of one typed Marketplace Profile.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum MarketplaceRevisionAddress<'a> {
    Agent(&'a crate::ids::AgentProfileId, u32, &'a str),
    Workspace(&'a crate::ids::WorkspaceProfileId, u32, &'a str),
    Sandbox(&'a crate::ids::SandboxProfileId, u32, &'a str),
}

/// Keep the exact variant, Profile identifier and revision of the same record.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_revision_address_rule(address, result)))]
pub fn marketplace_revision_address(
    address: MarketplaceRevisionAddress<'_>,
) -> (crate::profiles::MarketplaceKind, &str, u32, &str) {
    use crate::profiles::MarketplaceKind;
    match address {
        MarketplaceRevisionAddress::Agent(id, number, published_at) => {
            (MarketplaceKind::Agent, id.as_str(), number, published_at)
        }
        MarketplaceRevisionAddress::Workspace(id, number, published_at) => (
            MarketplaceKind::Workspace,
            id.as_str(),
            number,
            published_at,
        ),
        MarketplaceRevisionAddress::Sandbox(id, number, published_at) => {
            (MarketplaceKind::Sandbox, id.as_str(), number, published_at)
        }
    }
}

/// Coordinates and signed write operands for the original Marketplace counter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MarketplaceUseCounterPlan<'a> {
    pub id: &'a str,
    pub schema: i64,
    pub count_field: &'static str,
    pub mirror_field: &'static str,
    pub count_expression: &'static str,
    pub mirror_expression: &'static str,
    pub storage_type: &'static str,
    pub initial: i64,
    pub increment: i64,
    pub limit: i64,
}

/// Apply one signed increment to the matching mirror pair, up to the largest BSON long.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_use_counter_plan_rule(id, schema, &result)))]
pub fn marketplace_use_counter_plan(id: &str, schema: i64) -> MarketplaceUseCounterPlan<'_> {
    proof! {
        reveal_strlit("uses_count");
        reveal_strlit("record.uses_count");
        reveal_strlit("$uses_count");
        reveal_strlit("$record.uses_count");
        reveal_strlit("long");
    }
    MarketplaceUseCounterPlan {
        id,
        schema,
        count_field: "uses_count",
        mirror_field: "record.uses_count",
        count_expression: "$uses_count",
        mirror_expression: "$record.uses_count",
        storage_type: "long",
        initial: 0,
        increment: 1,
        limit: i64::MAX,
    }
}

/// The storage operation selected by the number of retained attempts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ActivityReservationWrite<'a, T> {
    Empty,
    Append(&'a T),
    Reserve(&'a [T]),
}

/// The empty batch completes without storage. A single attempt uses append.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_reservation_write_rule(rows, result)))]
pub fn activity_reservation_write<T>(rows: &[T]) -> ActivityReservationWrite<'_, T> {
    let count = rows.len();
    if count == 0 {
        ActivityReservationWrite::Empty
    } else if count == 1 {
        ActivityReservationWrite::Append(&rows[0])
    } else {
        ActivityReservationWrite::Reserve(rows)
    }
}

/// A reservation stays live only while strictly positive time remains.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_deadline_live_rule(remaining, result)))]
pub fn activity_deadline_live(remaining: Option<(u64, u32)>) -> bool {
    match remaining {
        Some((seconds, nanos)) => seconds > 0 || nanos > 0,
        None => false,
    }
}

/// Reuse the existing batch only when its observed result can still be upgraded.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_reusable_batch_rule(existing, result)))]
pub fn activity_reusable_batch<B, R>(existing: Option<(B, Option<R>)>) -> Option<(B, R)> {
    match existing {
        Some((batch, Some(result))) => Some((batch, result)),
        _ => None,
    }
}

/// Query the selected kind alone, or all original Profile collections in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marketplace_list_collections_rule(selected, result)))]
pub fn marketplace_list_collections(
    selected: Option<crate::profiles::MarketplaceKind>,
) -> [Option<crate::profiles::MarketplaceKind>; 3] {
    use crate::profiles::MarketplaceKind::{Agent, Sandbox, Workspace};
    match selected {
        Some(kind) => [Some(kind), None, None],
        None => [Some(Agent), Some(Workspace), Some(Sandbox)],
    }
}

/// Exact storage predicates for a public Marketplace list.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MarketplaceListVisibility<'a, T> {
    pub schema: i64,
    pub visibility: &'static str,
    pub internal: bool,
    pub published_after: i64,
    pub published_at_type: &'static str,
    pub excluded_holds: Option<&'a [T]>,
    pub search: Option<&'a str>,
}

/// Preserve every observed hold and ignore an empty normalized search.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures marketplace_list_visibility_rule(schema, held, search, &result)
))]
pub fn marketplace_list_visibility<'a, T>(
    schema: i64,
    held: &'a [T],
    search: Option<&'a str>,
) -> MarketplaceListVisibility<'a, T> {
    proof! { reveal_strlit("public"); reveal_strlit("string"); }
    MarketplaceListVisibility {
        schema,
        visibility: "public",
        internal: true,
        published_after: 0,
        published_at_type: "string",
        excluded_holds: if held.is_empty() { None } else { Some(held) },
        search: match search {
            Some(text) if !text.is_empty() => Some(text),
            _ => None,
        },
    }
}

/// A point read checks the schema. Batch readback also checks both stored IDs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_stored_readback_rule(version, retained_ids, result)))]
pub fn activity_stored_readback(version: i64, retained_ids: Option<(&str, &str)>) -> bool {
    version == crate::activity_storage::mongo::ACTIVITY_SCHEMA_VERSION
        && match retained_ids {
            Some((envelope, record)) => envelope == record,
            None => true,
        }
}

/// Exact storage values for the pending Activity write filter.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityPendingWriteValues<'a> {
    pub id: &'a str,
    pub schema: i64,
    pub schema_types: [&'static str; 2],
    pub status: &'static str,
    pub code: &'static str,
}

/// Match the exact Activity occurrence only while its outcome is unconfirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_pending_write_values_rule(id, code, &result)))]
pub fn activity_pending_write_values<'a>(
    id: &'a str,
    code: &'static str,
) -> ActivityPendingWriteValues<'a> {
    proof! { reveal_strlit("int"); reveal_strlit("long"); reveal_strlit("failed"); }
    ActivityPendingWriteValues {
        id,
        schema: crate::activity_storage::mongo::ACTIVITY_SCHEMA_VERSION,
        schema_types: ["int", "long"],
        status: "failed",
        code,
    }
}

/// Preserve full elapsed milliseconds and discard only sub-millisecond precision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_duration_millis_rule(seconds, nanos, result)))]
pub fn activity_duration_millis(seconds: u64, nanos: u32) -> u128 {
    u128::from(seconds) * 1_000 + u128::from(nanos / 1_000_000)
}
