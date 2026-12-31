use vstd::prelude::proof;
use vstd::std_specs::iter::IteratorSpec;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn activity_duplicate_batch_rule(
    write_concern_error: bool, codes: &[i32], confirmed: bool,
) -> bool {
    let duplicates = codes@.len() > 0
        && (forall|i: int| 0 <= i < codes@.len() ==> #[trigger] codes@[i] == 11000);
    confirmed <==> !write_concern_error && duplicates
}

pub open spec fn activity_index_rule(
    exclude_successful_reads: bool, actor_filtered: bool, action_filtered: bool,
    audit_ready: bool, global_ready: bool, index: ActivityQueryIndex,
) -> bool {
    let default_audit = exclude_successful_reads && !actor_filtered && !action_filtered;
    match index {
        ActivityQueryIndex::Audit => default_audit && audit_ready,
        ActivityQueryIndex::Global => default_audit && !audit_ready && global_ready,
        ActivityQueryIndex::Unhinted => !default_audit || (!audit_ready && !global_ready),
    }
}

pub open spec fn optional_limit(value: Option<u16>, maximum: int) -> bool {
    value is None || 1 <= value->Some_0 <= maximum
}

pub open spec fn concurrency_rule(
    relay: Option<u16>, previews: Option<u16>, opens: Option<u16>,
    result: Option<ConcurrencyRefusal>,
) -> bool {
    let relay_valid = optional_limit(relay, 4096);
    let preview_valid = optional_limit(previews, 8);
    let open_valid = optional_limit(opens, 41);
    match result {
        Some(ConcurrencyRefusal::OrdinaryRelay) => !relay_valid,
        Some(ConcurrencyRefusal::FilePreview) => relay_valid && !preview_valid,
        Some(ConcurrencyRefusal::AgentOpen) => relay_valid && preview_valid && !open_valid,
        None => relay_valid && preview_valid && open_valid,
    }
}

pub open spec fn settings_rule(facts: SettingsFacts, result: Option<SettingsRefusal>) -> bool {
    let valid = seq![
        60 <= facts.checkpoint_seconds <= 86_400,
        60 <= facts.idle_seconds <= 86_400,
        facts.grace_valid,
        facts.owner_limit <= 65_535,
        facts.visitor_limit <= 65_535,
        facts.sandbox_revision > 0,
        facts.workspace_revision > 0,
        facts.agent_revision > 0,
    ];
    let refusal: int = match result {
        Some(SettingsRefusal::CheckpointInterval) => 0,
        Some(SettingsRefusal::IdleInterval) => 1,
        Some(SettingsRefusal::GraceTimestamp) => 2,
        Some(SettingsRefusal::OwnerLimit) => 3,
        Some(SettingsRefusal::VisitorLimit) => 4,
        Some(SettingsRefusal::SandboxRevision) => 5,
        Some(SettingsRefusal::WorkspaceRevision) => 6,
        Some(SettingsRefusal::AgentRevision) => 7,
        None => 8,
    };
    (forall|prior: int| 0 <= prior < refusal ==> #[trigger] valid[prior])
        && (refusal < valid.len() ==> !valid[refusal])
}

pub open spec fn agent_open_rule(sessions: usize, requests: usize, result: u16) -> bool {
    let one_third = if sessions <= requests { sessions as int / 3 } else { requests as int / 3 };
    1 <= result <= 41
        && (one_third < 1 ==> result == 1)
        && (1 <= one_third <= 41 ==> result == one_third)
        && (one_third > 41 ==> result == 41)
}

pub open spec fn grace_rule(
    was_enabled: bool, old_seconds: u64, enabled: bool, seconds: u64,
    has_grace: bool, result: GraceUpdate,
) -> bool {
    let reusable = was_enabled && old_seconds == seconds && has_grace;
    match result {
        GraceUpdate::Clear => !enabled,
        GraceUpdate::Preserve => enabled && reusable,
        GraceUpdate::Start => enabled && !reusable,
    }
}

pub open spec fn quota_rule(
    default: u16, override_limit: Option<u16>, public_limit: Option<u16>, result: u16,
) -> bool {
    let configured = if let Some(cap) = override_limit { cap } else { default };
    match public_limit {
        None => result == configured,
        Some(ceiling) => result <= configured && result <= ceiling
            && (result == configured || result == ceiling),
    }
}

pub open spec fn profile_command_kind_rule(bytes: &[u8], result: Option<ProfileCommandKind>) -> bool {
    let valid_bytes = 1 <= bytes@.len() <= 4096
        && (forall|i: int| 0 <= i < bytes@.len() ==> #[trigger] bytes@[i] != 0);
    let has_newline = exists|i: int| 0 <= i < bytes@.len() && #[trigger] bytes@[i] == b'\n';
    match result {
        None => !valid_bytes,
        Some(ProfileCommandKind::SingleLine) => valid_bytes && !has_newline,
        Some(ProfileCommandKind::Multiline) => valid_bytes && has_newline,
    }
}

pub open spec fn profile_command_admission_rule<E>(
    kind: Option<ProfileCommandKind>, complete_heredoc: bool, refusal: E, result: Result<(), E>,
) -> bool {
    let accepted = kind == Some(ProfileCommandKind::SingleLine)
        || (kind == Some(ProfileCommandKind::Multiline) && complete_heredoc);
    (accepted ==> result == Ok(())) && (!accepted ==> result == Err(refusal))
}

pub open spec fn internal_profile_visibility_rule<E>(
    internal: bool, private: bool, refusal: E, result: Result<(), E>,
) -> bool {
    (internal && !private ==> result == Err(refusal))
        && ((!internal || private) ==> result == Ok(()))
}

pub open spec fn heredoc_marker_at(line: Seq<u8>, i: int) -> bool {
    line[i] == b'<' && line[i + 1] == b'<'
}

pub open spec fn heredoc_marker_rule(line: &[u8], result: Option<usize>) -> bool {
    match result {
        None => forall|i: int| 0 <= i && i + 1 < line@.len()
            ==> #[trigger] line@[i] != b'<' || line@[i + 1] != b'<',
        Some(index) => {
            &&& index as int + 1 < line@.len()
            &&& heredoc_marker_at(line@, index as int)
            &&& forall|i: int| 0 <= i < index ==> #[trigger] line@[i] != b'<' || line@[i + 1] != b'<'
        }
    }
}

pub open spec fn heredoc_delimiter_bounds_rule(token: &[u8], result: (usize, usize)) -> bool {
    let length = token@.len() as int;
    let quoted = 2 <= length && (token@[0] == b'\'' || token@[0] == b'"')
        && token@[0] == token@[length - 1];
    &&& 0 <= result.0 <= result.1 <= length
    &&& (quoted ==> result.0 == 1 && result.1 == length - 1)
    &&& (!quoted ==> result.0 == 0 && result.1 == length)
}

pub open spec fn heredoc_ascii_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t' || byte == b'\n' || byte == b'\x0c' || byte == b'\r'
}

pub open spec fn heredoc_token_end_rule(declaration: &[u8], result: usize) -> bool {
    &&& result <= declaration@.len()
    &&& result < declaration@.len() ==> heredoc_ascii_space(declaration@[result as int])
    &&& forall|i: int| 0 <= i < result ==> !heredoc_ascii_space(#[trigger] declaration@[i])
}

pub open spec fn heredoc_terminator_rule(
    line: &[u8], delimiter: &[u8], strip_tabs: bool, result: bool,
) -> bool {
    let prefix_len = line@.len() as int - delimiter@.len() as int;
    result <==> {
        &&& 0 < delimiter@.len() <= line@.len()
        &&& (!strip_tabs ==> prefix_len == 0)
        &&& (strip_tabs ==> delimiter@[0] != b'\t')
        &&& forall|i: int| 0 <= i < prefix_len ==> #[trigger] line@[i] == b'\t'
        &&& forall|i: int| 0 <= i < delimiter@.len()
                ==> line@[prefix_len + i] == #[trigger] delimiter@[i]
    }
}

pub open spec fn complete_heredoc_pair(lines: Seq<HeredocLine<'_>>, start: int, end: int) -> bool {
    match lines[start].declaration {
        None => false,
        Some((delimiter, strip_tabs)) =>
            heredoc_terminator_rule(lines[end].text, delimiter, strip_tabs, true),
    }
}

pub open spec fn complete_heredoc_rule(lines: &[HeredocLine<'_>], result: bool) -> bool {
    result <==> exists|start: int, end: int|
        0 <= start < end < lines@.len() && #[trigger] complete_heredoc_pair(lines@, start, end)
}

pub open spec fn image_name_byte(byte: u8) -> bool {
    alphanumeric(byte) || byte == b'.' || byte == b'_' || byte == b'-' || byte == b'/' || byte == b':'
}

pub open spec fn lowercase_hex(byte: u8) -> bool {
    decimal_digit(byte) || b'a' <= byte <= b'f'
}

pub open spec fn runtime_image_header(input: Seq<u8>, name_len: int) -> bool {
    &&& alphanumeric(input[0])
    &&& alphanumeric(input[name_len - 1])
    &&& input.subrange(name_len, name_len + 8) =~= seq![b'@', b's', b'h', b'a', b'2', b'5', b'6', b':']
}

pub open spec fn runtime_image_rule(input: Seq<u8>, result: bool) -> bool {
    let repository_end = input.len() as int - 72;
    result <==> {
        &&& 1 <= repository_end <= 2048
        &&& runtime_image_header(input, repository_end)
        &&& forall|i: int| 0 <= i < repository_end ==> image_name_byte(#[trigger] input[i])
        &&& forall|i: int| 0 < i < repository_end && #[trigger] input[i] == b'/' ==> input[i - 1] != b'/'
        &&& forall|i: int| repository_end + 8 <= i < input.len() ==> lowercase_hex(#[trigger] input[i])
    }
}

pub open spec fn repository_visibility_rule(
    private: bool, disabled: bool, strict: bool, public: bool, result: bool,
) -> bool {
    result <==> !private && !disabled && (strict ==> public)
}

pub open spec fn reference_visibility_rule(
    same_owner: bool, public: bool, retired: bool, inherited: bool, result: bool,
) -> bool {
    result <==> inherited || (same_owner || public) && !retired
}

pub open spec fn availability_rule(
    count: u8, warmup: bool, public: bool, result: Option<AvailabilityRefusal>,
) -> bool {
    let count_valid = 1 <= count <= 5;
    let can_warm = warmup ==> public;
    match result {
        None => count_valid && can_warm,
        Some(AvailabilityRefusal::Count) => !count_valid,
        Some(AvailabilityRefusal::PublicRequired) => count_valid && !can_warm,
    }
}

pub open spec fn switch_override_rule(value: Option<bool>, default: bool, result: bool) -> bool {
    (value is None ==> result == default) && (value is Some ==> result == value->Some_0)
}

pub open spec fn switch_entry_transition_rule(
    default: bool, before: Option<bool>, after: Option<bool>, result: SwitchEntryTransition,
) -> bool {
    &&& result.before_override == before
    &&& result.after_override == after
    &&& (result.before_effective <==> before == Some(true) || (before is None && default))
    &&& (result.after_effective <==> after == Some(true) || (after is None && default))
}

pub open spec fn switch_digest_digit(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'A' <= byte <= b'F' || b'a' <= byte <= b'f'
}

pub open spec fn switch_row_uuid_rule<E>(
    bits: u128, input: &str, canonical: &str, malformed: E, result: Result<(), E>,
) -> bool {
    let valid = bits > 0 && input@ == canonical@;
    (valid ==> result == Ok(())) && (!valid ==> result == Err(malformed))
}

pub open spec fn stored_switch_version_fields_rule<E>(
    revision: i64, schema: i32, registry: i32, malformed: E,
    result: Result<(i64, u16, u16), E>,
) -> bool {
    let valid = revision >= 0 && 0 <= schema <= 65_535 && 0 <= registry <= 65_535;
    match result {
        Ok((value, doc_schema, registry_version)) => valid && value == revision
            && doc_schema as int == schema && registry_version as int == registry,
        Err(error) => !valid && error == malformed,
    }
}

pub open spec fn switch_row_envelope_rule<E>(
    identity_matches: bool, committed_at_ms: i64, malformed: E, result: Result<(), E>,
) -> bool {
    let valid = identity_matches && committed_at_ms >= 0;
    (valid ==> result == Ok(())) && (!valid ==> result == Err(malformed))
}

pub open spec fn switch_receipt_values_rule(
    default: bool, before: Option<bool>, after: Option<bool>,
    before_effective: bool, after_effective: bool, result: bool,
) -> bool {
    let before_value = before == Some(true) || (before is None && default);
    let after_value = after == Some(true) || (after is None && default);
    result <==> before_effective == before_value && after_effective == after_value
}

pub open spec fn switch_receipt_diff_rule<E>(
    count: usize, strictly_ordered: bool, effects_match: bool, malformed: E, result: Result<(), E>,
) -> bool {
    let valid = count > 0 && strictly_ordered && effects_match;
    (valid ==> result == Ok(())) && (!valid ==> result == Err(malformed))
}

pub open spec fn switch_receipt_digest_rule(digest: &[u8], valid: bool) -> bool {
    valid <==> digest@.len() == 64
        && (forall|i: int| 0 <= i < digest@.len() ==> switch_digest_digit(#[trigger] digest@[i]))
}

pub open spec fn switch_change_rule(change: SwitchChangeFacts, accepted: bool) -> bool {
    let edits = change.has_set_values || change.reset_count > 0;
    let active_and_disjoint = !change.has_inactive_keys && !change.sets_and_resets_same_key;
    let unique_resets = change.distinct_reset_count == change.reset_count;
    let valid_issue = match change.issue { None => true, Some(number) => number > 0 };
    accepted <==> edits && active_and_disjoint && unique_resets && !change.initializing && valid_issue
}

pub open spec fn profile_revision_identity_rule(
    reference_id: &str, reference_revision: u32, stored_id: &str, stored_revision: u32, result: bool,
) -> bool {
    result <==> reference_id@ == stored_id@ && reference_revision == stored_revision
}

pub open spec fn profile_reference_digest_rule(
    actual: &str, expected: &str, result: Result<(), &'static str>,
) -> bool {
    (actual@ == expected@ ==> result == Ok(()))
        && (actual@ != expected@ ==> result == Err("profile reference digest disagrees"))
}

pub open spec fn inherited_profile_evidence_rule(
    parent: &str, fork: Option<(&str, u32)>, id: &str, revision: u32, result: bool,
) -> bool {
    let exact_source = match fork {
        Some((source, source_revision)) => source@ == id@ && source_revision == revision,
        None => false,
    };
    result <==> parent@ == id@ || exact_source
}

pub open spec fn profile_cursor_rule<T>(
    next: Option<T>, repeated: bool, result: Result<Option<T>, &'static str>,
) -> bool {
    (next is Some && repeated ==> result == Err("profile revision cursor repeated"))
        && ((next is None || !repeated) ==> result == Ok(next))
}

pub open spec fn marketplace_enabled_rule<E>(
    enabled: bool, disabled: E, result: Result<(), E>,
) -> bool {
    (enabled ==> result == Ok(())) && (!enabled ==> result == Err(disabled))
}

pub open spec fn marketplace_trust_rule(
    owner: &str, consumer: &str, has_effects: bool, digest: &str,
    confirmed: Option<&str>, result: Result<Option<&str>, &str>,
) -> bool {
    let needs_confirmation = owner@ != consumer@ && has_effects;
    let verified = confirmed is Some && (confirmed->Some_0)@ == digest@;
    &&& !needs_confirmation ==> result == Ok(None)
    &&& needs_confirmation && verified ==> result == Ok(Some(digest))
    &&& needs_confirmation && !verified ==> result == Err(digest)
}

pub open spec fn owner_quota_preflight_rule<T>(
    owner: &str, revision: Option<u64>, store: Option<T>, result: Result<T, OwnerQuotaRefusal>,
) -> bool {
    let valid_owner = catalogue_text_rule(owner, true);
    let valid_revision = revision is None || revision->Some_0 < 9_007_199_254_740_991;
    match result {
        Ok(chosen) => valid_owner && valid_revision && store == Some(chosen),
        Err(OwnerQuotaRefusal::InvalidOwner) => !valid_owner,
        Err(OwnerQuotaRefusal::InvalidRevision) => valid_owner && !valid_revision,
        Err(OwnerQuotaRefusal::StoreUnavailable) => valid_owner && valid_revision && store is None,
    }
}

pub open spec fn owner_quota_default_rule(raw: u32, result: Result<u16, &'static str>) -> bool {
    match result {
        Ok(limit) => limit as int == raw,
        Err(message) => u16::MAX < raw && message@ == "Invalid Sandbox limit"@,
    }
}

pub open spec fn owner_quota_operation_rule(
    change: Option<(u64, Option<u16>)>, result: OwnerQuotaOperation,
) -> bool {
    match result {
        OwnerQuotaOperation::Read => change is None,
        OwnerQuotaOperation::Change { revision, limit } => change == Some((revision, limit)),
    }
}

pub open spec fn settings_edit_revision_rule(
    actual: u64, expected: u64, result: Result<(), (u64, u64)>,
) -> bool {
    (actual == expected ==> result == Ok(()))
        && (actual != expected ==> result == Err((expected, actual)))
}

pub open spec fn budget_sub_rollout_rule(foundation: bool, feature: bool, result: bool) -> bool {
    result <==> foundation && feature
}

pub open spec fn platform_validation_order_rule(
    concurrency: Option<ConcurrencyRefusal>, invalid_budget: bool,
    settings: Option<SettingsRefusal>, result: Option<PlatformValidationRefusal>,
) -> bool {
    match result {
        Some(PlatformValidationRefusal::Concurrency(error)) => concurrency == Some(error),
        Some(PlatformValidationRefusal::Budget) => concurrency is None && invalid_budget,
        Some(PlatformValidationRefusal::Settings(error)) =>
            concurrency is None && !invalid_budget && settings == Some(error),
        None => concurrency is None && !invalid_budget && settings is None,
    }
}

pub open spec fn grace_timestamp_rule(parsed: Option<bool>, result: bool) -> bool {
    result <==> parsed != Some(false)
}

pub open spec fn budget_required_policies_rule(
    enabled: bool, platform: bool, default_policy: bool, owners: usize, result: bool,
) -> bool {
    result <==> (enabled ==> platform && (default_policy || owners > 0))
}

pub open spec fn budget_model_count_rule(count: usize, result: bool) -> bool {
    result <==> count <= 64
}

pub open spec fn budget_owner_count_rule(count: usize, result: bool) -> bool {
    result <==> count <= 1_024
}

pub open spec fn id_already_seen_rule(previous: &[&str], id: &str, result: bool) -> bool {
    result <==> exists|i: int| 0 <= i < previous@.len() && (#[trigger] previous@[i])@ == id@
}

pub open spec fn catalogue_ids_rule(ids: &[&str], result: bool) -> bool {
    result <==> {
        &&& ids@.len() <= 1000
        &&& forall|i: int| 0 <= i < ids@.len() ==> catalogue_text_rule(#[trigger] ids@[i], true)
        &&& forall|i: int, j: int| #![trigger ids@[i], ids@[j]]
            0 <= i < j < ids@.len() ==> ids@[i]@ != ids@[j]@
    }
}

pub open spec fn budget_owner_id_rule(owner: &str, result: bool) -> bool {
    result <==> exists|i: int| 0 <= i < owner@.len() && !(#[trigger] owner@[i]).is_whitespace()
}

pub open spec fn scanner_version_rule(status: i32, pinned: bool, result: bool) -> bool {
    result <==> status == 0 && pinned
}

pub open spec fn range_start_rule(cursor: Option<i64>, before: Option<i64>, result: RangeStart) -> bool {
    let use_cursor = cursor is Some && (before is Some ==> cursor->Some_0 < before->Some_0);
    match result {
        RangeStart::Cursor => use_cursor,
        RangeStart::Before(limit) => !use_cursor && before == Some(limit),
        RangeStart::Unbounded => !use_cursor && before is None,
    }
}

pub open spec fn valid_skill_byte(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
}

pub open spec fn skill_id_rule(bytes: Seq<u8>, result: bool) -> bool {
    result <==> 1 <= bytes.len() <= 64
        && forall|i: int| 0 <= i < bytes.len() ==> valid_skill_byte(#[trigger] bytes[i])
}

pub open spec fn first_dot(bytes: Seq<u8>, i: int) -> bool {
    0 <= i <= bytes.len()
        && (i < bytes.len() ==> bytes[i] == b'.')
        && forall|j: int| 0 <= j < i ==> (#[trigger] bytes[j]) != b'.'
}

pub open spec fn decimal_digit(byte: u8) -> bool {
    48 <= byte <= 57
}

pub open spec fn power_of_ten(i: nat) -> int
    decreases i,
{
    if i == 0 { 1 } else { 10 * power_of_ten((i - 1) as nat) }
}

pub open spec fn decimal_value(bytes: Seq<u8>) -> int
    decreases bytes.len(),
{
    if bytes.len() == 0 { 0 }
    else { 10 * decimal_value(bytes.drop_last()) + bytes.last() as int - 48 }
}

pub open spec fn valid_decimal(bytes: Seq<u8>) -> bool {
    bytes.len() > 0 && (bytes.len() > 1 ==> bytes[0] != b'0')
        && forall|i: int| 0 <= i < bytes.len() ==> decimal_digit(#[trigger] bytes[i])
}

pub open spec fn canonical_decimal(bytes: Seq<u8>, result: Option<u64>) -> bool {
    match result {
        Some(value) => valid_decimal(bytes) && value == decimal_value(bytes),
        None => !valid_decimal(bytes),
    }
}

pub open spec fn release_spelling(bytes: Seq<u8>, dot: int) -> bool {
    0 < dot < bytes.len() - 1 && bytes[dot] == b'.'
        && valid_decimal(bytes.subrange(0, dot))
        && valid_decimal(bytes.subrange(dot + 1, bytes.len() as int))
}

pub open spec fn release_key_rule(bytes: Seq<u8>, result: Option<(u64, u64)>) -> bool {
    match result {
        Some((major, minor)) => 3 <= bytes.len() <= 20
            && exists|dot: int| #[trigger] release_spelling(bytes, dot)
                && major == decimal_value(bytes.subrange(0, dot))
                && minor == decimal_value(bytes.subrange(dot + 1, bytes.len() as int)),
        None => bytes.len() > 20 || !(exists|dot: int| #[trigger] release_spelling(bytes, dot)),
    }
}


pub open spec fn range_bound_rule(millis: i64, audit: bool, result: BoundFields) -> bool {
    result.millis == millis && result.append_action_max == audit
}

pub open spec fn attribution_rule(revision: u64, metadata_revision: u64, result: bool) -> bool {
    result <==> revision == metadata_revision
}

pub open spec fn stored_settings_revision_rule(revision: i64, result: Option<u64>) -> bool {
    &&& result is None <==> revision < 0
    &&& result is Some ==> result->Some_0 as int == revision as int
}

pub open spec fn visitor_cap_rule(opt_in: bool, initial: u32, result: u32) -> bool {
    (opt_in ==> result == 2) && (!opt_in ==> result == initial)
}

pub open spec fn period_rule(start: Option<u64>, end: Option<u64>, result: Option<(u64, u64)>) -> bool {
    match result {
        Some((lower, upper)) => start == Some(lower) && end == Some(upper) && lower < upper,
        None => !(start matches Some(lower) && end matches Some(upper) && lower < upper),
    }
}

pub open spec fn spend_levels_rule(
    cap: u64, warning_percent: u8, stop_percent: u8, reserve: u64, lag: u64,
    result: Option<(u64, u64, u64)>
) -> bool {
    let max = u64::MAX as int;
    let warning = cap as int * warning_percent / 100;
    let stop = cap as int * stop_percent / 100;
    let disposable = stop - reserve - lag;
    match result {
        Some((w, s, d)) => w == warning && s == stop && d == disposable && d > 0,
        None => warning > max || stop > max || disposable <= 0,
    }
}


pub open spec fn catalogue_label_rule(display: bool, name: bool, label: CatalogueLabel) -> bool {
    match label {
        CatalogueLabel::DisplayName => display,
        CatalogueLabel::ProviderName => !display && name,
        CatalogueLabel::Id => !display && !name,
    }
}

pub open spec fn catalogue_http_status_rule(status: u16, result: bool) -> bool {
    result <==> status == 200
}

pub open spec fn settings_fence_rule(matched: u64, result: bool) -> bool {
    result <==> matched == 1
}

pub open spec fn same_concurrency_limits(left: ConcurrencySettings, right: ConcurrencySettings) -> bool {
    &&& left.ordinary_relay_requests == right.ordinary_relay_requests
    &&& left.file_preview_concurrency == right.file_preview_concurrency
    &&& left.agent_open_concurrency == right.agent_open_concurrency
}

pub open spec fn settings_concurrency_observation_rule(
    previous: (u64, ConcurrencySettings),
    next: (u64, ConcurrencySettings),
    revision: u64,
    limits: ConcurrencySettings,
    notified: bool,
) -> bool {
    let newer = revision > previous.0;
    &&& next.0 == if newer { revision } else { previous.0 }
    &&& same_concurrency_limits(next.1, if newer { limits } else { previous.1 })
    &&& notified == (newer && !same_concurrency_limits(previous.1, limits))
}

pub open spec fn catalogue_http_length_rule(advertised: Option<u64>, result: bool) -> bool {
    result <==> advertised is None || advertised->Some_0 <= 1_048_576
}

pub open spec fn catalogue_http_chunk_rule(buffered: usize, incoming: usize, result: bool) -> bool {
    result <==> buffered as int + incoming as int <= 1_048_576
}

pub open spec fn catalogue_size_rule(count: usize, accepted: bool) -> bool {
    accepted <==> count <= 1000
}

pub open spec fn catalogue_control(character: char) -> bool {
    (character as u32) < 32 || 127 <= (character as u32) < 160
}

pub open spec fn catalogue_text_rule(value: &str, accepted: bool) -> bool {
    let text = value@;
    let admissible = {
        &&& 0 < text.len()
        &&& value.spec_bytes().len() <= 256
        &&& !text[0].is_whitespace() && !text.last().is_whitespace()
        &&& forall|i: int| 0 <= i < text.len() ==> !catalogue_control(#[trigger] text[i])
    };
    accepted <==> admissible
}

pub open spec fn catalogue_label_text_rule(
    display: Option<&str>, name: Option<&str>, result: CatalogueLabel,
) -> bool {
    let display_admissible = display is Some && catalogue_text_rule(display->Some_0, true);
    let name_admissible = name is Some && catalogue_text_rule(name->Some_0, true);
    match result {
        CatalogueLabel::DisplayName => display_admissible,
        CatalogueLabel::ProviderName => !display_admissible && name_admissible,
        CatalogueLabel::Id => !display_admissible && !name_admissible,
    }
}

pub open spec fn agent_model_rule(id: &str, result: bool) -> bool {
    let bytes = id.spec_bytes();
    result <==> id@ == "codex-auto-review"@
        || (bytes.len() >= 5
            && bytes.take(4) =~= seq![b'g', b'p', b't', b'-']
            && decimal_digit(bytes[4])
            && forall|i: int| 5 <= i < bytes.len() ==> workspace_name_byte(#[trigger] bytes[i]))
}

pub open spec fn profile_page_limit_rule(limit: u16, accepted: bool) -> bool {
    accepted <==> 1 <= limit <= 200
}

pub open spec fn profile_page_has_next_rule(remaining: usize, limit: u16, has_next: bool) -> bool {
    has_next <==> remaining as int >= limit as int + 1
}

pub open spec fn draft_version_rule(stored: u64, expected: u64, proposed: u64, accepted: bool) -> bool {
    accepted <==> stored == expected && proposed as int == stored as int + 1
}

pub open spec fn profile_revision_successor_rule(latest: Option<u32>, result: Option<u32>) -> bool {
    let previous = match latest { Some(number) => number as int, None => 0 };
    match result {
        Some(number) => number as int == previous + 1,
        None => previous == u32::MAX,
    }
}

pub open spec fn switch_change_id_rule(epoch: u128, operation_id: u128, accepted: bool) -> bool {
    accepted <==> 0 < epoch && 0 < operation_id
}

pub open spec fn switch_version_advance_rule<E>(
    epoch: u128, revision: i64, expected_epoch: u128, expected_revision: i64,
    conflict: E, result: Result<i64, E>,
) -> bool {
    let compatible = epoch == expected_epoch && revision == expected_revision;
    let successor = revision as int + 1;
    let allowed = compatible && 1 <= successor <= i64::MAX;
    match result {
        Ok(next) => allowed && next as int == successor,
        Err(error) => !allowed && error == conflict,
    }
}

pub open spec fn switch_capability_rule<E>(granted: bool, forbidden: E, result: Result<(), E>) -> bool {
    (granted ==> result == Ok(())) && (!granted ==> result == Err(forbidden))
}

pub open spec fn switch_write_source_rule<E>(
    platform_source: Option<bool>, disabled: E, result: Result<(), E>,
) -> bool {
    ((result == Ok(())) <==> platform_source == Some(true))
        && (platform_source != Some(true) ==> result == Err(disabled))
}

pub open spec fn switch_read_install_rule<T, E>(
    installation: Result<T, E>, older_revision: bool, result: Result<(), E>,
) -> bool {
    let usable = installation is Ok || older_revision;
    (usable ==> result == Ok(())) && (!usable ==> result == Err(installation->Err_0))
}

pub open spec fn switch_read_overrides_rule<T>(
    versions_match: bool, writes_enabled: bool, stored: T, result: (Option<T>, bool),
) -> bool {
    &&& (versions_match ==> result.0 == Some(stored))
    &&& (!versions_match ==> result.0 is None)
    &&& (result.1 <==> versions_match && writes_enabled)
}

pub open spec fn switch_history_request_rule(epoch: u128, limit: u32, accepted: bool) -> bool {
    accepted <==> 0 < epoch && 1 <= limit <= 100
}

pub open spec fn switch_history_admission_rule<E>(
    configure: bool, read_activity: bool, epoch: u128, limit: u32,
    forbidden: E, invalid: E, result: Result<(), E>,
) -> bool {
    let authorized = configure && read_activity;
    let valid_page = epoch != 0 && 1 <= limit <= 100;
    (!authorized ==> result == Err(forbidden))
        && (authorized && !valid_page ==> result == Err(invalid))
        && (authorized && valid_page ==> result == Ok(()))
}

pub open spec fn profile_metadata_rule(
    blank_name: bool, name_bytes: usize, description_bytes: usize, result: Option<ProfileMetadataRefusal>,
) -> bool {
    let name_valid = !blank_name && name_bytes <= 80;
    let description_valid = description_bytes <= 2_000;
    match result {
        Some(ProfileMetadataRefusal::Name) => !name_valid,
        Some(ProfileMetadataRefusal::Description) => name_valid && !description_valid,
        None => name_valid && description_valid,
    }
}

pub open spec fn marketplace_visibility_rule(public: bool, retired: bool, visible: bool) -> bool {
    visible <==> public && !retired
}

pub open spec fn budget_write_rule(
    compatible: bool, request_compatible: bool, cloud_compatible: bool,
    includes_budget: bool, includes_requests: bool, includes_cloud: bool, result: bool,
) -> bool {
    let has_policy = includes_budget || includes_requests || includes_cloud;
    result <==> (has_policy ==> compatible)
        && (includes_requests ==> request_compatible)
        && (includes_cloud ==> cloud_compatible)
}

pub open spec fn budget_write_refusal_rule<E>(
    compatible: bool, request_compatible: bool, cloud_compatible: bool,
    includes_budget: bool, includes_requests: bool, includes_cloud: bool,
    unavailable: E, result: Result<(), E>,
) -> bool {
    let allowed = ((includes_budget || includes_requests || includes_cloud) ==> compatible)
        && (includes_requests ==> request_compatible)
        && (includes_cloud ==> cloud_compatible);
    (allowed ==> result == Ok(())) && (!allowed ==> result == Err(unavailable))
}


pub open spec fn alphanumeric(byte: u8) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
}

pub open spec fn workspace_name_byte(byte: u8) -> bool {
    alphanumeric(byte) || byte == 45 || byte == 46 || byte == 95
}

pub open spec fn workspace_name_rule(bytes: Seq<u8>, result: bool) -> bool {
    result <==> 1 <= bytes.len() <= 64 && alphanumeric(bytes[0])
        && forall|i:int| 0 < i < bytes.len() ==> workspace_name_byte(#[trigger] bytes[i])
}

pub open spec fn model_connection_rule(
    own_credentials: bool, managed_grant: bool, legacy_grant: bool, result: ModelConnection,
) -> bool {
    match result {
        ModelConnection::Subscription => own_credentials,
        ModelConnection::Managed => !own_credentials && (managed_grant || !legacy_grant),
        ModelConnection::LegacyManaged => !own_credentials && !managed_grant && legacy_grant,
    }
}

pub open spec fn trust_confirmation_rule(
    same_owner: bool, has_effects: bool, matching: bool, result: Confirmation,
) -> bool {
    let required = !same_owner && has_effects;
    match result {
        Confirmation::Unneeded => !required,
        Confirmation::Accepted => required && matching,
        Confirmation::MissingOrChanged => required && !matching,
    }
}

pub open spec fn change_revision_rule(revision: u64, result: u64) -> bool {
    revision <= result && (result == revision + 1 || result == u64::MAX)
        && (revision < u64::MAX ==> result == revision + 1)
}

pub open spec fn trigger_pause_audit_rule(
    current: bool, requested: bool, revision: u64, plan: TriggerPauseAudit,
) -> bool {
    let same_state = current == requested;
    let advances = !same_state && revision < u64::MAX;
    &&& plan.write == !same_state
    &&& (advances ==> plan.revision as int == revision as int + 1)
    &&& (!advances ==> plan.revision == revision)
    &&& (requested ==> plan.status@ == "paused"@)
    &&& (!requested ==> plan.status@ == "running"@)
}

pub open spec fn agent_content_rule(
    blank_model: bool, skill_count: usize, prompt_bytes: usize, empty_identity: bool,
    result: Option<AgentContentRefusal>,
) -> bool {
    let valid_count = skill_count <= 32;
    let valid_prompt = prompt_bytes <= 32_768;
    match result {
        Some(AgentContentRefusal::Model) => blank_model,
        Some(AgentContentRefusal::SkillCount) => !blank_model && !valid_count,
        Some(AgentContentRefusal::SystemPrompt) => !blank_model && valid_count && !valid_prompt,
        Some(AgentContentRefusal::SkillIdentity) =>
            !blank_model && valid_count && valid_prompt && empty_identity,
        None => !blank_model && valid_count && valid_prompt && !empty_identity,
    }
}

pub open spec fn sandbox_capacity_rule(
    bounds: SandboxBounds, capacity: SandboxCapacity, result: Option<SandboxCapacityRefusal>,
) -> bool {
    let cpu = bounds.min_cpu_millis <= capacity.cpu_millis <= bounds.max_cpu_millis;
    let memory = bounds.min_memory_mib <= capacity.memory_mib <= bounds.max_memory_mib;
    let workspace_limit = 1 <= capacity.max_workspaces <= 16;
    let agent_limit = 1 <= capacity.max_agents <= 16;
    let workspace_references = capacity.workspace_profiles <= capacity.max_workspaces
        && !capacity.has_unpublished_reference;
    let valid_resources = cpu && memory && capacity.image_valid;
    match result {
        Some(SandboxCapacityRefusal::Cpu) => !cpu,
        Some(SandboxCapacityRefusal::Memory) => cpu && !memory,
        Some(SandboxCapacityRefusal::RuntimeImage) => cpu && memory && !capacity.image_valid,
        Some(SandboxCapacityRefusal::WorkspaceLimit) => valid_resources && !workspace_limit,
        Some(SandboxCapacityRefusal::AgentLimit) => valid_resources && workspace_limit && !agent_limit,
        Some(SandboxCapacityRefusal::WorkspaceReference) =>
            valid_resources && workspace_limit && agent_limit && !workspace_references,
        None => valid_resources && workspace_limit && agent_limit && workspace_references,
    }
}

pub open spec fn stored_concurrency_settings_rule(
    grouped: ConcurrencySettings, open_limit: Option<u16>, result: ConcurrencySettings,
) -> bool {
    &&& result.ordinary_relay_requests == grouped.ordinary_relay_requests
    &&& result.file_preview_concurrency == grouped.file_preview_concurrency
    &&& result.agent_open_concurrency == open_limit
}


pub open spec fn settings_write_revision_rule(
    expected_revision: u64, has_changes: bool, result: Option<SettingsWriteRevision>,
) -> bool {
    &&& (result is Some) <==> expected_revision as int <= i64::MAX as int
    &&& result is Some ==> {
        let plan = result->Some_0;
        &&& plan.expected as int == expected_revision as int
        &&& plan.upsert <==> expected_revision == 0
        &&& (plan.attribution_revision is Some) <==> has_changes
        &&& plan.attribution_revision is Some ==>
            plan.attribution_revision->Some_0 as int == expected_revision as int + 1
    }
}


pub open spec fn settings_readback_revision_rule(stored: Option<u64>, result: u64) -> bool {
    &&& stored is None ==> result == 0
    &&& stored is Some ==> result == stored->Some_0
}


pub open spec fn catalogue_scope_rule(
    has_public: bool, has_legacy: bool, result: Option<CatalogueService>,
) -> bool {
    match result {
        Some(CatalogueService::Public) => has_public,
        Some(CatalogueService::Legacy) => !has_public && has_legacy,
        None => !has_public && !has_legacy,
    }
}

pub open spec fn catalogue_credential_expiry_rule(
    managed: bool, observation: Option<(u64, Option<u64>)>, decision: CatalogueExpiryDecision,
) -> bool {
    let elapsed = match observation {
        Some((expires_at, Some(now))) => now >= expires_at,
        _ => false,
    };
    match decision {
        CatalogueExpiryDecision::Unmanaged => !managed,
        CatalogueExpiryDecision::InvalidEvidence => managed && observation is None,
        CatalogueExpiryDecision::Expired => managed && elapsed,
        CatalogueExpiryDecision::Current => managed && observation is Some && !elapsed,
    }
}


pub open spec fn profile_summary_scan_rule(limit: u16, result: (i64, u32)) -> bool {
    let profiles = limit as int + 1;
    &&& result.0 as int == profiles
    &&& result.1 as int == profiles + 2 * profiles
}

pub open spec fn summary_publication_row_rule(
    previous: u8, lookahead: bool, result: Result<(u8, SummaryPublicationRow), &'static str>,
) -> bool {
    match result {
        Err(text) => previous >= 2 && text@ == "profile summary revision is outside its source page"@,
        Ok((count, action)) => {
            &&& previous < 2
            &&& count as int == previous as int + 1
            &&& (action is Lookahead) == lookahead
            &&& (action is Latest) == (!lookahead && count == 1)
            &&& (action is Older) == (!lookahead && count == 2)
        },
    }
}

pub open spec fn summary_publication_source_rule(
    actual: Option<&str>, current: Option<&str>, result: Result<(), &'static str>,
) -> bool {
    let same = match (actual, current) {
        (Some(actual), Some(current)) => actual@ == current@,
        (None, None) => true,
        _ => false,
    };
    match result {
        Ok(()) => same,
        Err(text) => !same && text@ == "profile summary revision has the wrong source"@,
    }
}

pub open spec fn summary_revision_order_rule(
    previous: Option<u32>, revision: u32, result: Result<(), &'static str>,
) -> bool {
    let descending = previous is None || revision < previous->Some_0;
    match result {
        Ok(()) => descending,
        Err(text) => !descending && text@ == "profile summary revisions are not newest first"@,
    }
}

pub open spec fn summary_id_before_rule(previous: &[u8], id: &[u8], before: bool) -> bool {
    before == lexicographically_before(previous@, id@)
}

pub open spec fn lexicographically_before(left: Seq<u8>, right: Seq<u8>) -> bool {
    ||| left.len() < right.len()
        && (forall|i: int| 0 <= i < left.len() ==> left[i] == #[trigger] right[i])
    ||| exists|i: int| 0 <= i < left.len() && i < right.len()
        && left[i] < #[trigger] right[i]
        && (forall|j: int| 0 <= j < i ==> left[j] == #[trigger] right[j])
}

pub open spec fn summary_profile_row_rule(
    count: usize, limit: u16, actual_owner: Option<&str>, owner: &str,
    result: Result<(), &'static str>,
) -> bool {
    let in_owner_page = count <= limit
        && actual_owner is Some && actual_owner->Some_0@ == owner@;
    match result {
        Ok(()) => in_owner_page,
        Err(text) => !in_owner_page && text@ == "profile summary is outside its owner page"@,
    }
}

pub open spec fn summary_page_end_rule<T>(
    items: Seq<T>, ids: Seq<String>, limit: u16, result: &(Vec<T>, Option<String>),
) -> bool {
    let lookahead = items.len() > limit;
    &&& result.0@ == if lookahead { items.drop_last() } else { items }
    &&& result.1 == if lookahead && ids.len() >= 2 { Some(ids[ids.len() - 2]) } else { None }
}

pub open spec fn retirement_write_match_rule(matched: u64, confirmed: bool) -> bool {
    confirmed <==> matched == 1
}

pub open spec fn retirement_readback_rule<E>(
    retired_profile_exists: bool, not_found: E, result: Result<(), E>,
) -> bool {
    match result {
        Ok(()) => retired_profile_exists,
        Err(error) => !retired_profile_exists && error == not_found,
    }
}

pub open spec fn profile_revision_lookup_key_rule(
    profile_id: &str, revision: u32, result: (&str, i64),
) -> bool {
    &&& result.0@ == profile_id@
    &&& result.1 as int == revision as int
}

pub open spec fn profile_publication_initial_guard_rule(initial_only: bool, result: Option<i64>) -> bool {
    match result {
        Some(previous) => initial_only && previous == 0,
        None => !initial_only,
    }
}

pub open spec fn profile_publication_miss_rule<E>(exists: bool, conflict: E, not_found: E, result: E) -> bool {
    (exists ==> result == conflict) && (!exists ==> result == not_found)
}

pub open spec fn profile_publication_revision_rule(revision: u64, result: Option<u32>) -> bool {
    match result {
        Some(number) => number as int == revision as int,
        None => revision > u32::MAX as u64,
    }
}

pub open spec fn profile_listing_plan_rule(
    owner: Option<&str>, public_only: bool, cursor: Option<&str>, result: &ProfileListingPlan,
) -> bool {
    &&& result.owner == owner
    &&& result.cursor == cursor
    &&& match result.public_visibility {
        Some(visibility) => public_only && visibility@ == "public"@,
        None => !public_only,
    }
}

pub open spec fn revision_page_profile_rule<E>(profile_found: bool, missing: E, result: Result<(), E>) -> bool {
    match result {
        Ok(()) => profile_found,
        Err(error) => !profile_found && error == missing,
    }
}

pub open spec fn profile_page_trim_rule<T>(rows: Seq<T>, limit: u16, result: &(Vec<T>, Option<usize>)) -> bool {
    let has_lookahead = rows.len() > limit;
    &&& result.0@ == if has_lookahead { rows.drop_last() } else { rows }
    &&& match result.1 {
        Some(index) => has_lookahead && index as int + 2 == rows.len(),
        None => !has_lookahead || rows.len() == 1,
    }
}

pub open spec fn profile_retry_pause_rule(attempt: usize, initial: bool, result: ProfileRetryPause) -> bool {
    match result {
        ProfileRetryPause::Immediate => attempt == 0,
        ProfileRetryPause::Yield => attempt > 0 && !initial,
        ProfileRetryPause::SleepMillis(millis) => {
            &&& initial && attempt > 0
            &&& (attempt == 1 ==> millis == 10)
            &&& (attempt == 2 ==> millis == 20)
            &&& (attempt == 3 ==> millis == 40)
            &&& (attempt == 4 ==> millis == 80)
            &&& (attempt >= 5 ==> millis == 160)
        },
    }
}

pub open spec fn operator_retirable_profile_rule<E>(
    id: &str, default_id: &str, protected: E, result: Result<(), E>,
) -> bool {
    match result {
        Ok(()) => id@ != default_id@,
        Err(error) => id@ == default_id@ && error == protected,
    }
}

pub open spec fn operator_retirement_write_rule<T>(
    updated: Option<T>, result: OperatorRetirementWrite<T>,
) -> bool {
    match result {
        OperatorRetirementWrite::Updated(row) => updated == Some(row),
        OperatorRetirementWrite::ReadExisting => updated is None,
    }
}

pub open spec fn operator_retirement_evidence_rule<E>(
    readback: bool, retired: bool, conflict: E, result: Result<(), E>,
) -> bool {
    match result {
        Ok(()) => !readback || retired,
        Err(error) => readback && !retired && error == conflict,
    }
}

pub open spec fn operator_profile_visibility_rule(public: Option<bool>, result: Option<&'static str>) -> bool {
    match public {
        Some(true) => result is Some && result->Some_0@ == "public"@,
        Some(false) => result is Some && result->Some_0@ == "private"@,
        None => result is None,
    }
}

pub open spec fn operator_inventory_kind_rule(filter: Option<&str>, kind: &str, includes: bool) -> bool {
    includes == (filter is None || filter->Some_0@ == kind@)
}

pub open spec fn operator_inventory_window_rule(count: usize, limit: u16, result: (usize, Option<usize>)) -> bool {
    let cap = limit as int;
    &&& result.0 as int == if count <= cap { count as int } else { cap }
    &&& match result.1 {
        Some(index) => count > cap && index as int + 1 == cap,
        None => count <= cap || cap == 0,
    }
}

pub open spec fn profile_draft_write_rule(expected: u64, proposed: u64, retired: bool, allowed: bool) -> bool {
    allowed == (!retired && proposed as int == expected as int + 1)
}

pub open spec fn profile_draft_availability_rule(kind: &str, warmup: bool, plan: (bool, bool)) -> bool {
    &&& plan.0 == (kind@ == "sandbox"@)
    &&& plan.1 == (kind@ == "sandbox"@ && warmup)
}

pub open spec fn retained_profile_kind_rule(
    retained: Option<bool>, fenced: Option<bool>, has_fence_date: bool,
    kind: Option<&str>, result: Option<RetainedProfileKind>,
) -> bool {
    let fenced_tombstone = retained == Some(true) && fenced == Some(true) && has_fence_date;
    let agent = fenced_tombstone && kind is Some && kind->Some_0@ == "agent"@;
    let workspace = fenced_tombstone && kind is Some && kind->Some_0@ == "workspace"@;
    let sandbox = fenced_tombstone && kind is Some && kind->Some_0@ == "sandbox"@;
    &&& (result == Some(RetainedProfileKind::Agent)) == agent
    &&& (result == Some(RetainedProfileKind::Workspace)) == workspace
    &&& (result == Some(RetainedProfileKind::Sandbox)) == sandbox
    &&& (result is None) == !(agent || workspace || sandbox)
}

pub open spec fn retained_profile_field_rule(
    row: Option<&str>, record: Option<&str>, canonical: &str, matches: bool,
) -> bool {
    matches == (row is Some && record is Some
        && row->Some_0@ == canonical@ && record->Some_0@ == canonical@)
}

pub open spec fn retained_profile_id_or_blank(id: Option<&str>) -> Seq<char> {
    match id {
        Some(value) => value@,
        None => ""@,
    }
}

pub open spec fn retained_profile_record_rule(
    has_draft: bool, has_fork: bool, retired_at: &str, recorded_retired_at: Option<&str>,
    row_id: Option<&str>, record_id: Option<&str>, allowed: bool,
) -> bool {
    allowed == (!has_draft && !has_fork && recorded_retired_at is Some
        && recorded_retired_at->Some_0@ == retired_at@
        && retained_profile_id_or_blank(row_id) == retained_profile_id_or_blank(record_id))
}

pub open spec fn profile_revision_row_rule(
    row_id: Option<&str>, row_revision: Option<i64>, id: &str, revision: u32,
    digest: &str, stored_digest: &str, matches: bool,
) -> bool {
    matches == (row_id is Some && row_id->Some_0@ == id@
        && row_revision is Some && row_revision->Some_0 as int == revision as int
        && digest@ == stored_digest@)
}

pub open spec fn profile_query_pair_matches(
    pair: (Option<ProfileQueryValue>, ProfileQueryValue),
) -> bool {
    let (stored, expected) = pair;
    match expected {
        ProfileQueryValue::Text(text) => match stored {
            Some(ProfileQueryValue::Text(actual)) => actual@ == text@,
            _ => false,
        },
        ProfileQueryValue::Int64(number) => stored == Some(ProfileQueryValue::Int64(number)),
        ProfileQueryValue::Null => stored == Some(ProfileQueryValue::Null),
    }
}

pub open spec fn profile_query_fields_rule(
    fields: Seq<(Option<ProfileQueryValue>, ProfileQueryValue)>, matches: bool,
) -> bool {
    matches <==> forall|i: int| 0 <= i < fields.len() ==> #[trigger] profile_query_pair_matches(fields[i])
}

pub open spec fn initial_profile_write_rule<E>(
    version: u64, forked: bool, write: InitialProfileWrite, conflict: E, result: Result<(), E>,
) -> bool {
    let draft = version == 1 && !forked;
    let publication = match write {
        InitialProfileWrite::CreateDraft => true,
        InitialProfileWrite::Publish { retired, visibility } =>
            !retired && visibility@ == "private"@,
    };
    let eligible = draft && publication;
    &&& (result == Ok(())) <==> eligible
    &&& (result == Err(conflict)) <==> !eligible
}

pub open spec fn workspace_publication_name_rule(
    prior: Seq<String>, name: String, recorded: Seq<String>, accepted: bool,
) -> bool {
    let duplicate = exists |i: int| 0 <= i < prior.len() && (#[trigger] prior[i])@ == name@;
    &&& accepted == !duplicate
    &&& recorded == (if duplicate { prior } else { prior.push(name) })
}

pub open spec fn profile_pin_digest_rule(expected: Option<&str>, observed: &str, matches: bool) -> bool {
    let same = expected is None || expected->Some_0@ == observed@;
    matches == same
}

pub open spec fn retained_availability_rule(
    expected: (&str, &str, &str), observed: (Option<&str>, Option<&str>, Option<&str>),
    keep: Option<bool>, result: RetainedAvailabilityAction,
) -> bool {
    let same = observed.0 is Some && observed.1 is Some && observed.2 is Some
        && (observed.0->Some_0@, observed.1->Some_0@, observed.2->Some_0@)
            == (expected.0@, expected.1@, expected.2@);
    match result {
        RetainedAvailabilityAction::Corrupt => !same || keep is None,
        RetainedAvailabilityAction::KeepAlive => same && keep == Some(true),
        RetainedAvailabilityAction::Fence => same && keep == Some(false),
    }
}

pub open spec fn switch_activity_followup_rule(
    duplicate_error: Option<bool>, result: SwitchActivityFollowup,
) -> bool {
    ((result is Complete) == (duplicate_error is None))
        && ((result is Confirm) == (duplicate_error == Some(true)))
        && ((result is Refuse) == (duplicate_error == Some(false)))
}

pub open spec fn owned_initial_agent_rule(
    expected: &str, owner: &str, internal: bool, visibility: &str, retired: bool, allowed: bool,
) -> bool {
    allowed == (owner@ == expected@ && internal && visibility@ == "private"@ && !retired)
}

pub open spec fn profile_text_view(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

pub open spec fn skill_view_matches(
    expected: (u8, &str, Option<&str>), observed: (u8, &str, Option<&str>),
) -> bool {
    expected.0 == observed.0 && expected.1@ == observed.1@
        && profile_text_view(expected.2) == profile_text_view(observed.2)
}

pub open spec fn agent_profile_content_match_rule(
    expected: AgentProfileContentView, observed: AgentProfileContentView, matches: bool,
) -> bool {
    let settings = expected.isolated == observed.isolated
        && profile_text_view(expected.model) == profile_text_view(observed.model)
        && expected.effort == observed.effort && expected.permission == observed.permission;
    let ordered_skills = expected.skills@.len() == observed.skills@.len()
        && (forall|i: int| 0 <= i < expected.skills@.len() ==>
            skill_view_matches(#[trigger] expected.skills@[i], observed.skills@[i]));
    matches == (settings && ordered_skills && expected.prompt@ == observed.prompt@)
}

pub open spec fn pinned_agent_roster_step_rule(
    completed: usize, declared: usize, resolved: usize, result: PinnedAgentRosterStep,
) -> bool {
    let pending = completed < resolved && completed <= u16::MAX as usize;
    let finished = completed == resolved && completed == declared;
    match result {
        PinnedAgentRosterStep::Build(index) => pending && index as usize == completed,
        PinnedAgentRosterStep::Complete => finished,
        PinnedAgentRosterStep::Refuse => !pending && !finished,
    }
}

pub open spec fn draft_pin_admission_gate_rule<E>(
    admission: Result<bool, E>, result: Result<(), Option<E>>,
) -> bool {
    ((result == Ok(())) == (admission == Ok(true)))
        && ((result == Err(None)) == (admission == Ok(false)))
        && (admission is Err ==> result == Err(Some(admission->Err_0)))
}

pub open spec fn draft_transaction_conflict_rule(
    unknown_commit: bool, code: Option<i32>, conflicted: bool,
) -> bool {
    conflicted == (unknown_commit || code == Some(112))
}

pub open spec fn draft_pin_read_rule(
    fence: Option<Option<bool>>, required: bool, exact_revision: Option<bool>,
    result: DraftPinRead,
) -> bool {
    let available = fence != Some(Some(true));
    let aggregate_present = fence is Some;
    let known = required || (aggregate_present && exact_revision == Some(true));
    match result {
        DraftPinRead::Refuse => !available,
        DraftPinRead::Validate => available && known,
        DraftPinRead::ReadRevision => available && !known && aggregate_present && exact_revision is None,
        DraftPinRead::Unresolved => available && !known
            && (!aggregate_present || exact_revision == Some(false)),
    }
}

pub open spec fn settings_write_followup_rule<T, E>(
    evidence: Result<Option<T>, Option<(bool, E)>>, result: SettingsWriteFollowup<T, E>,
) -> bool {
    match result {
        SettingsWriteFollowup::Decode(row) => evidence == Ok(Some(row)),
        SettingsWriteFollowup::ReadConflict => evidence == Ok(None)
            || (evidence is Err && evidence->Err_0 is Some && evidence->Err_0->Some_0.0),
        SettingsWriteFollowup::ReferenceUnavailable => evidence == Err(None),
        SettingsWriteFollowup::Unavailable(error) => evidence == Err(Some((false, error))),
    }
}

pub open spec fn marketplace_fork_guard_rule(
    kind: crate::profiles::MarketplaceKind, guarded: (&str, &str),
) -> bool {
    let collection_names = match kind {
        crate::profiles::MarketplaceKind::Agent => ("agent_profiles"@, "agent_profile_revisions"@),
        crate::profiles::MarketplaceKind::Workspace => ("workspace_profiles"@, "workspace_profile_revisions"@),
        crate::profiles::MarketplaceKind::Sandbox => ("sandbox_profiles"@, "sandbox_profile_revisions"@),
    };
    (guarded.0@, guarded.1@) == collection_names
}

pub open spec fn inactivity_fence_rule<R>(
    observed: Option<(u64, Option<R>)>, missing: R, action: InactivityFenceAction<R>,
) -> bool {
    match action {
        InactivityFenceAction::Fence(revision) => observed == Some((revision, None)),
        InactivityFenceAction::Refuse(reason) => (observed is None && reason == missing)
            || (observed is Some && observed->Some_0.1 == Some(reason)),
    }
}

pub open spec fn binding_keeps_alive_rule(observed: Option<bool>, keep: bool) -> bool {
    keep == (observed == Some(true))
}

pub open spec fn catalogue_keep_alive_rule(stored: Option<bool>, action: CatalogueKeepAlive) -> bool {
    &&& (action is KeepAlive) == (stored == Some(true))
    &&& (action is ReadRetained) == (stored is None)
    &&& (action is Fence) == (stored == Some(false))
}

pub open spec fn authoring_description_rule(description: Option<&[u8]>, allowed: bool) -> bool {
    match description {
        None => allowed,
        Some(bytes) => allowed == (bytes@.len() <= 6_144
            && forall|i: int| 0 <= i < bytes@.len() ==> (#[trigger] bytes@[i]) != 0),
    }
}

pub open spec fn binding_profile_key_rule(
    kind: RetainedProfileKind, digest: &str, result: &(String, u32),
) -> bool {
    result.1 == 1 && result.0@ == (match kind {
        RetainedProfileKind::Agent => "agp_"@,
        RetainedProfileKind::Workspace => "wkp_"@,
        RetainedProfileKind::Sandbox => "sbp_"@,
    }) + digest@
}

pub open spec fn required_bound_profile<T, E>(
    content: Option<T>, missing: E, result: Result<T, E>,
) -> bool {
    match result {
        Ok(value) => content == Some(value),
        Err(error) => content is None && error == missing,
    }
}

pub open spec fn bot_profile_pin_order<'a>(
    sandbox: (&'a str, u32, &'a str),
    workspace: (&'a str, u32, &'a str),
    agent: (&'a str, u32, &'a str),
    reads: Seq<BotProfilePin<'a>>,
) -> bool {
    &&& reads.len() == 3
    &&& reads[0] == BotProfilePin::Sandbox(sandbox)
    &&& reads[1] == BotProfilePin::Workspace(workspace)
    &&& reads[2] == BotProfilePin::Agent(agent)
}

pub open spec fn budget_timezone_name_rule(bytes: Seq<u8>, accepted: bool) -> bool {
    accepted == (bytes.len() <= 128)
}

pub open spec fn budget_day_offset_rule(
    day: i32, epoch: i32, index: Option<u64>,
) -> bool {
    match index {
        None => day < epoch,
        Some(days) => days as int == day as int - epoch as int,
    }
}

pub open spec fn budget_reset_plan_rule<T>(
    gap: bool, earlier: T, action: BudgetResetAction<T>,
) -> bool {
    match action {
        BudgetResetAction::ReadTransition(timestamp) => gap && timestamp == earlier,
        BudgetResetAction::At(timestamp) => !gap && timestamp == earlier,
    }
}

pub open spec fn configured_owner_rule(
    owners: &[&str], owner: &str, result: Option<usize>,
) -> bool {
    match result {
        Some(i) => i < owners@.len() && owners@[i as int]@ == owner@
            && (forall|j: int| 0 <= j < i ==> (#[trigger] owners@[j])@ != owner@),
        None => forall|i: int| 0 <= i < owners@.len() ==> (#[trigger] owners@[i])@ != owner@,
    }
}

pub open spec fn budget_policy_entry_rule(
    kind: BudgetPolicyEntry, prior: &[&str], id: &str, allowed: bool,
) -> bool {
    allowed == ((kind is Model || budget_owner_id_rule(id, true))
        && forall|i: int| 0 <= i < prior@.len() ==> (#[trigger] prior@[i])@ != id@)
}

pub open spec fn admitted_budget_quote_rule(
    model: Result<(), crate::budget::BudgetError>,
    owner: Option<Result<(), crate::budget::BudgetError>>,
    result: Result<(), crate::budget::BudgetError>,
) -> bool {
    &&& (model is Err ==> result == model)
    &&& (model == Ok(()) && owner is Some ==> result == owner->Some_0)
    &&& (model == Ok(()) && owner is None ==> result == Err(crate::budget::BudgetError::InvalidPolicy))
}

pub open spec fn budget_error_wire_fields_rule(error: crate::budget::BudgetError, fields: (u32, &str)) -> bool {
    &&& (error is OwnerExhausted) == (fields.0 == 0 && fields.1@ == "owner_exhausted"@)
    &&& (error is TurnExhausted) == (fields.0 == 1 && fields.1@ == "turn_exhausted"@)
    &&& (error is Unavailable) == (fields.0 == 2 && fields.1@ == "unavailable"@)
    &&& (error is InvalidPolicy) == (fields.0 == 3 && fields.1@ == "invalid_policy"@)
    &&& (error is PlatformExhausted) == (fields.0 == 4 && fields.1@ == "platform_exhausted"@)
}

pub open spec fn budget_error_from_wire_index_rule(index: u32, result: Option<crate::budget::BudgetError>) -> bool {
    &&& (result == Some(crate::budget::BudgetError::OwnerExhausted)) == (index == 0)
    &&& (result == Some(crate::budget::BudgetError::TurnExhausted)) == (index == 1)
    &&& (result == Some(crate::budget::BudgetError::Unavailable)) == (index == 2)
    &&& (result == Some(crate::budget::BudgetError::InvalidPolicy)) == (index == 3)
    &&& (result == Some(crate::budget::BudgetError::PlatformExhausted)) == (index == 4)
    &&& (result is None) == (index > 4)
}

pub open spec fn marketplace_publication_scan_rule(expected: u32, allowed: bool) -> bool {
    allowed == (expected > 0)
}

pub open spec fn marketplace_revision_step_rule(
    seen: u32, observed: u32, result: Result<u32, MarketplaceRevisionRefusal>,
) -> bool {
    let next = seen as int + 1;
    match result {
        Ok(revision) => revision as int == next && revision == observed,
        Err(MarketplaceRevisionRefusal::Overflow) => next > u32::MAX as int,
        Err(MarketplaceRevisionRefusal::Discontinuity) => next <= u32::MAX as int && next != observed as int,
    }
}

pub open spec fn marketplace_publication_matches_rule(
    expected: u32, seen: u32, expected_at: Option<&str>, latest_at: Option<&str>, matches: bool,
) -> bool {
    let dates_match = match expected_at {
        Some(date) => latest_at is Some && latest_at->Some_0@ == date@,
        None => latest_at is None,
    };
    matches == (expected == seen && dates_match)
}

pub open spec fn marketplace_visibility_plan_rule(
    internal: bool,
    kind: crate::profiles::MarketplaceKind,
    requested: &str,
    plan: MarketplaceVisibilityPlan,
) -> bool {
    &&& (plan is Refuse) == internal
    &&& (plan is ScanBeforeWrite) == (!internal && requested@ == "public"@)
    &&& (plan is WriteWithWarmupDisabled) == (!internal && requested@ != "public"@ && kind is Sandbox)
    &&& (plan is Write) == (!internal && requested@ != "public"@ && !(kind is Sandbox))
}

pub open spec fn marketplace_public_row_rule(
    internal: bool, visibility: &str, retired: bool, visible: bool,
) -> bool {
    visible <==> !(internal || retired || visibility@ != "public"@)
}

pub open spec fn marketplace_publication_metadata_rule(
    revision: u32, published_at: Option<&str>, valid: bool,
) -> bool {
    valid <==> ((revision > 0) == (published_at is Some))
}

pub open spec fn marketplace_publication_timestamp_rule(
    declared: Option<&str>, observed: &str, valid: bool,
) -> bool {
    valid <==> (declared is Some && declared->Some_0@ == observed@)
}

pub open spec fn marketplace_author_display_rule(
    label: Option<&str>, owner: &str, system_owner: &str, result: &str,
) -> bool {
    &&& (label is Some ==> result@ == label->Some_0@)
    &&& (label is None && owner@ == system_owner@ ==> result@ == "CMA"@)
    &&& (label is None && owner@ != system_owner@ ==> result@ == "Author unavailable"@)
}

pub open spec fn marketplace_public_lookup_rule(
    id: &str, result: (&str, &str, bool),
) -> bool {
    &&& result.0@ == id@
    &&& result.1@ == "public"@
    &&& result.2
}

pub open spec fn marketplace_owned_lookup_rule(
    id: &str, owner: &str, result: (&str, &str),
) -> bool {
    &&& result.0@ == id@
    &&& result.1@ == owner@
}

pub open spec fn marketplace_fork_dispatch_rule(
    profile: crate::profiles::MarketplaceKind, revision: crate::profiles::MarketplaceKind,
    result: Option<crate::profiles::MarketplaceKind>,
) -> bool {
    result == if profile == revision { Some(profile) } else { None }
}

pub open spec fn marketplace_fork_guard_values_rule(
    id: &str, revision: u32, schema: i64, values: &MarketplaceForkGuardValues,
) -> bool {
    &&& values.id@ == id@
    &&& values.revision as int == revision as int
    &&& values.schema == schema
    &&& values.visibility@ == "public"@
    &&& values.internal
    &&& values.erasure_fenced
}

pub open spec fn marketplace_fork_initial_values_rule<I, O, D>(
    id: I, owner: O, source_id: I, revision: u32, description: String, draft: D,
    values: &MarketplaceForkInitialValues<I, O, D>,
) -> bool {
    &&& values.id == id
    &&& values.owner == owner
    &&& values.description@ == description@
    &&& values.visibility == crate::profiles::ProfileVisibility::Private
    &&& values.forked_from == Some((source_id, revision))
    &&& values.uses_count == 0
    &&& values.draft == draft
    &&& values.draft_version == 1
    &&& !values.internal
    &&& values.retired_at is None
}

pub open spec fn marketplace_locator_kind_rule(
    locator: &crate::profiles::MarketplaceLocator, result: crate::profiles::MarketplaceKind,
) -> bool {
    use crate::profiles::{MarketplaceKind, MarketplaceLocator};
    result == match locator {
        MarketplaceLocator::Agent(_) => MarketplaceKind::Agent,
        MarketplaceLocator::Workspace(_) => MarketplaceKind::Workspace,
        MarketplaceLocator::Sandbox(_) => MarketplaceKind::Sandbox,
    }
}

pub open spec fn marketplace_locator_id_rule(
    locator: &crate::profiles::MarketplaceLocator, result: &str,
) -> bool {
    use crate::profiles::MarketplaceLocator;
    result@ == match locator {
        MarketplaceLocator::Agent(id) => id.0@,
        MarketplaceLocator::Workspace(id) => id.0@,
        MarketplaceLocator::Sandbox(id) => id.0@,
    }
}

pub open spec fn marketplace_collection_pair_rule<T>(
    kind: crate::profiles::MarketplaceKind, agent: [T; 2], workspace: [T; 2],
    sandbox: [T; 2], result: [T; 2],
) -> bool {
    use crate::profiles::MarketplaceKind;
    result@ == match kind {
        MarketplaceKind::Agent => agent@,
        MarketplaceKind::Workspace => workspace@,
        MarketplaceKind::Sandbox => sandbox@,
    }
}

pub open spec fn marketplace_fork_ordered_guards_rule<D>(
    kind: crate::profiles::MarketplaceKind, aggregate: D, revision: D, guards: [(&str, D); 2],
) -> bool {
    &&& marketplace_fork_guard_rule(kind, (guards@[0].0, guards@[1].0))
    &&& guards@[0].1 == aggregate
    &&& guards@[1].1 == revision
}

pub open spec fn marketplace_revision_address_rule(
    address: MarketplaceRevisionAddress, result: (crate::profiles::MarketplaceKind, &str, u32, &str),
) -> bool {
    use crate::profiles::MarketplaceKind;
    let (kind, id, revision, published_at) = match address {
        MarketplaceRevisionAddress::Agent(id, revision, published_at) => (MarketplaceKind::Agent, id.0@, revision, published_at@),
        MarketplaceRevisionAddress::Workspace(id, revision, published_at) => (MarketplaceKind::Workspace, id.0@, revision, published_at@),
        MarketplaceRevisionAddress::Sandbox(id, revision, published_at) => (MarketplaceKind::Sandbox, id.0@, revision, published_at@),
    };
    &&& result.0 == kind
    &&& result.1@ == id
    &&& result.2 == revision
    &&& result.3@ == published_at
}

pub open spec fn marketplace_use_counter_plan_rule(
    id: &str, schema: i64, plan: &MarketplaceUseCounterPlan,
) -> bool {
    &&& plan.id@ == id@
    &&& plan.schema == schema
    &&& plan.count_field@ == "uses_count"@
    &&& plan.mirror_field@ == "record.uses_count"@
    &&& plan.count_expression@ == "$uses_count"@
    &&& plan.mirror_expression@ == "$record.uses_count"@
    &&& plan.storage_type@ == "long"@
    &&& plan.initial == 0
    &&& plan.increment == 1
    &&& plan.limit == i64::MAX
}

pub open spec fn activity_reservation_write_rule<T>(
    rows: &[T], result: ActivityReservationWrite<T>,
) -> bool {
    match result {
        ActivityReservationWrite::Empty => rows@.len() == 0,
        ActivityReservationWrite::Append(record) => rows@.len() == 1 && *record == rows@[0],
        ActivityReservationWrite::Reserve(batch) => rows@.len() > 1 && batch@ == rows@,
    }
}

pub open spec fn activity_deadline_live_rule(remaining: Option<(u64, u32)>, live: bool) -> bool {
    match remaining {
        Some((seconds, nanos)) => live == (seconds as int * 1_000_000_000 + nanos as int > 0),
        None => !live,
    }
}

pub open spec fn activity_reusable_batch_rule<B, R>(
    existing: Option<(B, Option<R>)>, reused: Option<(B, R)>,
) -> bool {
    match existing {
        Some((batch, Some(result))) => reused == Some((batch, result)),
        Some((_, None)) => reused is None,
        None => reused is None,
    }
}

pub open spec fn marketplace_list_collections_rule(
    selected: Option<crate::profiles::MarketplaceKind>,
    collections: [Option<crate::profiles::MarketplaceKind>; 3],
) -> bool {
    use crate::profiles::MarketplaceKind::{Agent, Sandbox, Workspace};
    match selected {
        Some(kind) => collections@ == seq![Some(kind), None, None],
        None => collections@ == seq![Some(Agent), Some(Workspace), Some(Sandbox)],
    }
}

pub open spec fn marketplace_list_visibility_rule<T>(
    schema: i64, held: &[T], search: Option<&str>, plan: &MarketplaceListVisibility<T>,
) -> bool {
    &&& plan.schema == schema
    &&& plan.visibility@ == "public"@
    &&& plan.internal
    &&& plan.published_after == 0
    &&& plan.published_at_type@ == "string"@
    &&& match plan.excluded_holds {
        Some(excluded) => held@.len() > 0 && excluded@ == held@,
        None => held@.len() == 0,
    }
    &&& match search {
        Some(text) => if text@.len() > 0 {
            plan.search is Some && plan.search->Some_0@ == text@
        } else { plan.search is None },
        None => plan.search is None,
    }
}

pub open spec fn activity_stored_readback_rule(
    version: i64, retained_ids: Option<(&str, &str)>, accepted: bool,
) -> bool {
    let exact = match retained_ids {
        Some((envelope, record)) => envelope@ == record@,
        None => true,
    };
    let current = version == crate::activity_storage::mongo::ACTIVITY_SCHEMA_VERSION;
    &&& accepted ==> current
    &&& accepted ==> exact
    &&& current && exact ==> accepted
}

pub open spec fn activity_pending_write_values_rule(
    id: &str, code: &str, values: &ActivityPendingWriteValues,
) -> bool {
    &&& values.id@ == id@
    &&& values.schema == crate::activity_storage::mongo::ACTIVITY_SCHEMA_VERSION
    &&& values.schema_types@[0]@ == "int"@
    &&& values.schema_types@[1]@ == "long"@
    &&& values.status@ == "failed"@
    &&& values.code@ == code@
}

pub open spec fn activity_duration_millis_rule(seconds: u64, nanos: u32, millis: u128) -> bool {
    let full = seconds as int * 1_000 + nanos as int / 1_000_000;
    &&& millis as int >= full
    &&& millis as int <= full
}

}
