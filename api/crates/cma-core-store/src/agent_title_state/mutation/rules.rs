#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Fallback,
    Generated,
    User,
}

// Rule — Automatic title publication settles retry unless the source is a retryable fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures title_completion_settled_rule(source, terminal_fallback, settled)))]
pub fn title_completion_settled(source: Source, terminal_fallback: bool) -> bool {
    terminal_fallback || !matches!(source, Source::Fallback)
}

// Rule — Use the exact recorded title timestamp when present, otherwise use the creation timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures title_set_at_rule(recorded, created, selected)))]
pub fn title_set_at<'a>(recorded: Option<&'a str>, created: &'a str) -> &'a str {
    match recorded {
        Some(recorded) => recorded,
        None => created,
    }
}

// Rule — Legacy null or missing metadata defaults to user; only stored source names are recognized.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_stored_source_rule(stored, result)))]
pub fn title_stored_source(stored: Option<&str>) -> Result<Source, ()> {
    match stored {
        None => Ok(Source::User),
        Some(value) if value == "user" => Ok(Source::User),
        Some(value) if value == "generated" => Ok(Source::Generated),
        Some(value) if value == "fallback" => Ok(Source::Fallback),
        Some(_) => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimMode {
    Generate,
    FallbackOnly,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimIdentity<'a> {
    pub holder: &'a str,
    pub token: &'a str,
    pub mode: ClaimMode,
    pub acquired_ms: i64,
    pub expires_ms: i64,
}

// Rule — Two claims are the same only when holder, token, mode and both timestamps are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_claim_identity_rule(stored, requested, result)))]
pub fn claim_identity(stored: &ClaimIdentity<'_>, requested: &ClaimIdentity<'_>) -> bool {
    stored.holder == requested.holder
        && stored.token == requested.token
        && (matches!(stored.mode, ClaimMode::FallbackOnly)
            == matches!(requested.mode, ClaimMode::FallbackOnly))
        && stored.acquired_ms == requested.acquired_ms
        && stored.expires_ms == requested.expires_ms
}

// Rule — A live claim belongs to the same request only when both retained credentials match exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures title_request_identity_rule(stored_holder, stored_token, requested_holder, requested_token, matched)))]
pub fn title_request_identity(
    stored_holder: &str,
    stored_token: &str,
    requested_holder: &str,
    requested_token: &str,
) -> bool {
    stored_holder == requested_holder && stored_token == requested_token
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Effect<'a> {
    Legacy,
    Ready,
    Unresolved,
    Accepted(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Mutation<'a> {
    User,
    Automatic {
        effect: Effect<'a>,
        proposed: &'a str,
        source: Source,
        requested: ClaimIdentity<'a>,
        completion: Option<ClaimIdentity<'a>>,
        lease: Option<ClaimIdentity<'a>>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settlement {
    Proceed,
    AlreadySet,
    Automatic(bool),
}

// Rule — Publish a user title only without a stored one, and an automatic title only with its live claim and a permitted effect.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_settlement_rule(existing, mutation, result)))]
pub fn settlement(existing: Option<Source>, mutation: Mutation<'_>) -> Settlement {
    let Mutation::Automatic {
        effect,
        proposed,
        source,
        requested,
        completion,
        lease,
    } = mutation
    else {
        return if existing.is_some() {
            Settlement::AlreadySet
        } else {
            Settlement::Proceed
        };
    };
    let completed = match completion {
        Some(stored) => claim_identity(&stored, &requested),
        None => false,
    };
    if matches!(existing, Some(Source::Generated | Source::User)) || completed {
        return Settlement::Automatic(completed);
    }

    let lease_matches = match lease {
        Some(stored) => claim_identity(&stored, &requested),
        None => false,
    };

    // A retained provider title can publish only its exact accepted text.
    // An unresolved effect accepts only a replacement fallback-only claim.
    let effect_permits = match effect {
        Effect::Legacy => true,
        Effect::Ready => matches!(source, Source::Fallback),
        Effect::Unresolved => {
            matches!(source, Source::Fallback) && matches!(requested.mode, ClaimMode::FallbackOnly)
        }
        Effect::Accepted(accepted) => matches!(source, Source::Generated) && accepted == proposed,
    };
    if !effect_permits
        || !lease_matches
        || (matches!(requested.mode, ClaimMode::FallbackOnly)
            && !matches!(source, Source::Fallback))
    {
        return Settlement::Automatic(false);
    }
    Settlement::Proceed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TitleProjection<'a> {
    Missing,
    Null,
    Text(&'a str),
    Other,
}

// Rule — Legacy absence is allowed; every explicit projection must agree with the retained Agent, and a value of another type never does.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures title_projection_rule(retained, projected, matches)))]
pub fn title_projection_matches(retained: Option<&str>, projected: TitleProjection<'_>) -> bool {
    match projected {
        TitleProjection::Missing => true,
        TitleProjection::Null => retained.is_none(),
        TitleProjection::Text(projected) => {
            matches!(retained, Some(retained) if retained == projected)
        }
        TitleProjection::Other => false,
    }
}

// Rule — A stored title cannot coexist with a regular lease and must have its source's matching authority.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures stored_title_authority_rule(source, attempted, has_lease, completed, allowed)))]
pub fn stored_title_authorized(
    source: Source,
    attempted: bool,
    has_lease: bool,
    completed: Option<ClaimMode>,
) -> bool {
    !has_lease
        && match source {
            Source::User => completed.is_none(),
            Source::Generated => attempted && matches!(completed, Some(ClaimMode::Generate)),
            Source::Fallback => attempted && completed.is_some(),
        }
}

// Rule — An Agent without a title cannot have any settled title metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures title_empty_metadata_rule(source, set_at, completed, user_token, allowed)))]
pub fn title_empty_metadata(source: bool, set_at: bool, completed: bool, user_token: bool) -> bool {
    !(source || set_at || completed || user_token)
}

// Rule — Retain the original user token only for a user title; reject tokens on automatic titles.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_user_token_rule(source, token, result)))]
pub fn title_user_token<T>(source: Option<Source>, token: Option<T>) -> Result<Option<T>, ()> {
    match (source, token) {
        (Some(Source::User), token) => Ok(token),
        (Some(_), Some(_)) => Err(()),
        _ => Ok(None),
    }
}

// Rule — Both regular and regeneration leases require a recorded attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures title_attempted_lease_rule(lease, attempted, allowed)))]
pub fn title_attempted_lease(lease: bool, attempted: bool) -> bool {
    !lease || attempted
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleEffectFloor {
    Missing,
    Int32(i32),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TitleEffectEnvelope<T> {
    Legacy,
    Ready,
    Decode(T),
    Corrupt,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TitleEffectCustody<T> {
    Missing,
    Null,
    Document(T),
    Other,
}

// Rule — Only an entirely absent envelope is legacy; a retained floor requires its original typed custody.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures title_effect_envelope_rule(floor, custody, selected)))]
pub fn title_effect_envelope<T>(
    floor: TitleEffectFloor,
    custody: TitleEffectCustody<T>,
) -> TitleEffectEnvelope<T> {
    match (floor, custody) {
        (TitleEffectFloor::Missing, TitleEffectCustody::Missing) => TitleEffectEnvelope::Legacy,
        (TitleEffectFloor::Int32(1), TitleEffectCustody::Null) => TitleEffectEnvelope::Ready,
        (TitleEffectFloor::Int32(2), TitleEffectCustody::Document(value)) => {
            TitleEffectEnvelope::Decode(value)
        }
        _ => TitleEffectEnvelope::Corrupt,
    }
}

// Rule — Only the exact two-field marker bypasses retained effect decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(unknown => ensures title_effect_marker_rule(fields, version, unresolved, unknown)))]
pub fn title_effect_legacy_marker(
    fields: usize,
    version: Option<i32>,
    unresolved: Option<bool>,
) -> bool {
    fields == 2 && version == Some(1) && unresolved == Some(true)
}

// Rule — BSON output and retained input share the exact inclusive custody size limit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures title_effect_bytes_rule(bytes, allowed)))]
pub fn title_effect_bytes(bytes: usize) -> bool {
    bytes <= 4096
}

// Rule — Accepted provider custody must belong to the queried Agent and the known record version.
#[cfg_attr(verus_keep_ghost, verus_spec(bound => ensures title_effect_binding_rule(version, intent_agent, outer_agent, bound)))]
pub fn title_effect_binding(version: u32, intent_agent: &str, outer_agent: Option<&str>) -> bool {
    version == 1 && matches!(outer_agent, Some(agent) if agent == intent_agent)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const REGENERATION_LEASE: &str = "title_regeneration_lease";

// Rule — Only a fallback title may observe a retained regeneration lease.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures title_regeneration_read_rule(source, read)))]
pub fn title_regeneration_read(source: Option<Source>) -> bool {
    matches!(source, Some(Source::Fallback))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RegenerationLeaseField<T> {
    Empty,
    Document(T),
    Malformed,
}

// Rule — A fallback title requires the original nested lease document, when present, and refuses other occupied field types.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_regeneration_envelope_rule(source, field, result)))]
pub fn title_regeneration_envelope<T>(
    source: Option<Source>,
    field: RegenerationLeaseField<T>,
) -> Result<Option<T>, ()> {
    if !title_regeneration_read(source) {
        return Ok(None);
    }
    match field {
        RegenerationLeaseField::Empty => Ok(None),
        RegenerationLeaseField::Document(value) => Ok(Some(value)),
        RegenerationLeaseField::Malformed => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TitleLeaseNamespace {
    Ordinary { clear: &'static str },
    Regeneration { parent: &'static str },
}

// Rule — Regular leases stay at the top level; regeneration leases use the exact nested field.
#[cfg_attr(verus_keep_ghost, verus_spec(namespace => ensures title_lease_namespace_rule(regenerating, namespace)))]
pub fn title_lease_namespace(regenerating: bool) -> TitleLeaseNamespace {
    if regenerating {
        TitleLeaseNamespace::Regeneration {
            parent: REGENERATION_LEASE,
        }
    } else {
        TitleLeaseNamespace::Ordinary {
            clear: REGENERATION_LEASE,
        }
    }
}

// Rule — Only elapsed Unix milliseconds representable by BSON's signed timestamp are accepted.
#[cfg_attr(verus_keep_ghost, verus_spec(signed => ensures title_claim_millis_rule(elapsed, signed)))]
pub fn title_claim_millis(elapsed: u128) -> Option<i64> {
    if elapsed <= i64::MAX as u128 {
        Some(elapsed as i64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TitleRetryCoordinates<Time> {
    pub attempts: u32,
    pub next_at: Option<Time>,
    pub settled: bool,
}

// Rule — The retry row retains its exact decoded metadata within the existing attempt limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_retry_metadata_rule(count, next_at, settled, maximum, result)))]
pub fn title_retry_metadata<Time>(
    count: Result<Option<i64>, ()>,
    next_at: Result<Option<Time>, ()>,
    settled: Result<Option<bool>, ()>,
    maximum: u32,
) -> Result<TitleRetryCoordinates<Time>, ()> {
    let (Ok(count), Ok(next_at), Ok(settled)) = (count, next_at, settled) else {
        return Err(());
    };
    let Some(attempts) = crate::rules::title_attempts(count.unwrap_or(0), maximum) else {
        return Err(());
    };
    Ok(TitleRetryCoordinates {
        attempts,
        next_at,
        settled: settled.unwrap_or(false),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TitleClaimColumns<Time> {
    pub holder: Option<String>,
    pub token: Option<String>,
    pub mode: Option<String>,
    pub acquired: Option<Time>,
    pub expires: Option<Time>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TitleClaimRecord<Time> {
    Absent,
    UserToken(String),
    Claim {
        holder: String,
        token: String,
        mode: String,
        acquired: Time,
        expires: Time,
    },
}

// Rule — Retain the original fields only for a complete claim or a token-only user completion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_claim_columns_rule(completion, columns, result)))]
pub fn title_claim_columns<Time>(
    completion: bool,
    columns: TitleClaimColumns<Time>,
) -> Result<TitleClaimRecord<Time>, ()> {
    match (
        columns.holder,
        columns.token,
        columns.mode,
        columns.acquired,
        columns.expires,
    ) {
        (None, None, None, None, None) => Ok(TitleClaimRecord::Absent),
        (None, Some(token), None, None, None)
            if completion && !token.is_empty() && token.as_str().as_bytes().len() <= 256 =>
        {
            Ok(TitleClaimRecord::UserToken(token))
        }
        (Some(holder), Some(token), Some(mode), Some(acquired), Some(expires)) => {
            Ok(TitleClaimRecord::Claim {
                holder,
                token,
                mode,
                acquired,
                expires,
            })
        }
        _ => Err(()),
    }
}

// Rule — A retained claim has bounded identifiers, the exact signed interval and a recognized mode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_stored_claim_mode_rule(holder, token, mode, acquired_ms, expires_ms, span_ms, result)))]
pub fn title_stored_claim_mode(
    holder: &str,
    token: &str,
    mode: &str,
    acquired_ms: i64,
    expires_ms: i64,
    span_ms: i64,
) -> Option<ClaimMode> {
    #[allow(clippy::needless_as_bytes)]
    if holder.as_bytes().len() > 256
        || token.is_empty()
        || token.as_bytes().len() > 256
        || expires_ms.checked_sub(acquired_ms) != Some(span_ms)
        || !holder.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !character.is_whitespace()))]
            |character: char| !character.is_whitespace(),
        )
    {
        return None;
    }
    if mode == "generate" {
        Some(ClaimMode::Generate)
    } else if mode == "fallback_only" {
        Some(ClaimMode::FallbackOnly)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InitialTitleMetadata<'a> {
    pub title: Option<&'a str>,
    pub source: Option<&'static str>,
    pub set_at: Option<&'a str>,
}

// Rule — Only a present initial title records user authority and the original creation time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_title_metadata_rule(title, created_at, result)))]
pub fn initial_title_metadata<'a>(
    title: Option<&'a str>,
    created_at: &'a str,
) -> InitialTitleMetadata<'a> {
    match title {
        Some(value) => InitialTitleMetadata {
            title: Some(value),
            source: Some("user"),
            set_at: Some(created_at),
        },
        None => InitialTitleMetadata {
            title: None,
            source: None,
            set_at: None,
        },
    }
}

// Rule — Ordinary Agent replacement leaves every retained title and custody field to the title writer.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures retained_title_fields_rule(fields)))]
pub fn retained_title_fields() -> [&'static str; 20] {
    [
        "title",
        "title_effect_floor",
        "title_effect_custody",
        "title_attempt_count",
        "title_next_attempt_at",
        "title_settled",
        REGENERATION_LEASE,
        "title_source",
        "title_set_at",
        "title_attempted",
        "title_lease_holder",
        "title_lease_token",
        "title_lease_mode",
        "title_lease_acquired_at",
        "title_lease_expires_at",
        "title_commit_holder",
        "title_commit_token",
        "title_commit_mode",
        "title_commit_acquired_at",
        "title_commit_expires_at",
    ]
}

// Rule — Keep the original five retained claim coordinates in their named fields.
#[cfg_attr(verus_keep_ghost, verus_spec(identity => ensures title_claim_identity_parts_rule(holder, token, mode, acquired_ms, expires_ms, identity)))]
pub fn title_claim_identity_parts<'a>(
    holder: &'a str,
    token: &'a str,
    mode: ClaimMode,
    acquired_ms: i64,
    expires_ms: i64,
) -> ClaimIdentity<'a> {
    ClaimIdentity {
        holder,
        token,
        mode,
        acquired_ms,
        expires_ms,
    }
}

// Rule — A completion belongs to a request only if the record exists and all five claim coordinates agree.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures title_completed_claim_matches_rule(completed, requested, matches)))]
pub fn title_completed_claim_matches(
    completed: Option<&ClaimIdentity<'_>>,
    requested: &ClaimIdentity<'_>,
) -> bool {
    match completed {
        Some(completed) => claim_identity(completed, requested),
        None => false,
    }
}

// Rule — The two retained claim modes use their exact historical BSON names.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures title_claim_mode_name_rule(mode, name)))]
pub fn title_claim_mode_name(mode: ClaimMode) -> &'static str {
    match mode {
        ClaimMode::Generate => "generate",
        ClaimMode::FallbackOnly => "fallback_only",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TitleOptionalColumn<T> {
    Absent,
    Value(T),
    Malformed,
}

// Rule — Without the column no attempt was recorded, a flag counts as stored, and any other kind is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_attempt_recorded_rule(column, result)))]
pub fn title_attempt_recorded(column: TitleOptionalColumn<bool>) -> Result<bool, ()> {
    match column {
        TitleOptionalColumn::Absent => Ok(false),
        TitleOptionalColumn::Value(attempted) => Ok(attempted),
        TitleOptionalColumn::Malformed => Err(()),
    }
}

// Rule — A missing or null column is absent, a correctly typed column retains its payload, and any other kind is corrupt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_optional_column_rule(column, result)))]
pub fn title_optional_column<T>(column: TitleOptionalColumn<T>) -> Result<Option<T>, ()> {
    match column {
        TitleOptionalColumn::Absent => Ok(None),
        TitleOptionalColumn::Value(value) => Ok(Some(value)),
        TitleOptionalColumn::Malformed => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ClaimFields {
    pub holder: &'static str,
    pub token: &'static str,
    pub mode: &'static str,
    pub acquired_at: &'static str,
    pub expires_at: &'static str,
}

// Rule — Lease and completion claims use the five original distinct field names in their retained namespaces.
#[cfg_attr(verus_keep_ghost, verus_spec(fields => ensures title_claim_field_names_rule(completion, fields)))]
pub fn title_claim_field_names(completion: bool) -> ClaimFields {
    let retained = retained_title_fields();
    let offset = if completion { 15 } else { 10 };
    ClaimFields {
        holder: retained[offset],
        token: retained[offset + 1],
        mode: retained[offset + 2],
        acquired_at: retained[offset + 3],
        expires_at: retained[offset + 4],
    }
}

// Rule — Clear each original claim field exactly once in retained holder, token, mode, acquisition and expiry order.
#[cfg_attr(verus_keep_ghost, verus_spec(ordered => ensures title_claim_field_order_rule(fields, ordered)))]
pub fn title_claim_field_order(fields: ClaimFields) -> [&'static str; 5] {
    [
        fields.holder,
        fields.token,
        fields.mode,
        fields.acquired_at,
        fields.expires_at,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TitleCompletionMetadata<'a> {
    pub title_field: &'static str,
    pub title: &'a str,
    pub source_field: &'static str,
    pub source: &'static str,
    pub set_at_field: &'static str,
    pub set_at: &'a str,
    pub token_field: &'static str,
    pub token: &'a str,
}

// Rule — Preserve the canonical title, source name, original set time and exact completion token under their original keys.
#[cfg_attr(verus_keep_ghost, verus_spec(metadata => ensures title_completion_metadata_rule(title, source, set_at, token, metadata)))]
pub fn title_completion_metadata<'a>(
    title: &'a str,
    source: Source,
    set_at: &'a str,
    token: &'a str,
) -> TitleCompletionMetadata<'a> {
    let source = match source {
        Source::Fallback => "fallback",
        Source::Generated => "generated",
        Source::User => "user",
    };
    TitleCompletionMetadata {
        title_field: "title",
        title,
        source_field: "title_source",
        source,
        set_at_field: "title_set_at",
        set_at,
        token_field: "title_commit_token",
        token,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimFieldValue<'a> {
    Text(&'a str),
    Millis(i64),
}

// Rule — Encode every original claim coordinate in its exact namespace field and retained order.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures title_claim_write_plan_rule(fields, identity, plan)))]
pub fn title_claim_write_plan<'a>(
    fields: ClaimFields,
    identity: ClaimIdentity<'a>,
) -> [(&'static str, ClaimFieldValue<'a>); 5] {
    [
        (fields.holder, ClaimFieldValue::Text(identity.holder)),
        (fields.token, ClaimFieldValue::Text(identity.token)),
        (
            fields.mode,
            ClaimFieldValue::Text(title_claim_mode_name(identity.mode)),
        ),
        (
            fields.acquired_at,
            ClaimFieldValue::Millis(identity.acquired_ms),
        ),
        (
            fields.expires_at,
            ClaimFieldValue::Millis(identity.expires_ms),
        ),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TitleOptionalText<'a> {
    Null,
    Text(&'a str),
}

// Rule — A present title retains its exact string, and an absent title is stored as null.
#[cfg_attr(verus_keep_ghost, verus_spec(column => ensures title_optional_text_rule(value, column)))]
pub fn title_optional_text(value: Option<&str>) -> TitleOptionalText<'_> {
    match value {
        Some(value) => TitleOptionalText::Text(value),
        None => TitleOptionalText::Null,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyTitleMarker {
    pub version_field: &'static str,
    pub version: i32,
    pub unresolved_field: &'static str,
    pub unresolved: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TitleEffectWritePlan {
    pub floor_field: &'static str,
    pub floor: i32,
    pub custody_field: &'static str,
    pub marker: Option<LegacyTitleMarker>,
}

// Rule — Ordinary initialization writes floor one with null custody. Legacy unresolved custody writes floor two and exactly the version-one unresolved marker.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures title_effect_write_plan_rule(legacy_unresolved, plan)))]
pub fn title_effect_write_plan(legacy_unresolved: bool) -> TitleEffectWritePlan {
    TitleEffectWritePlan {
        floor_field: "title_effect_floor",
        floor: if legacy_unresolved { 2 } else { 1 },
        custody_field: "title_effect_custody",
        marker: if legacy_unresolved {
            Some(LegacyTitleMarker {
                version_field: "version",
                version: 1,
                unresolved_field: "legacy_unresolved",
                unresolved: true,
            })
        } else {
            None
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TitleMutationData<I, T, C, S> {
    Automatic {
        claim: C,
        title: T,
        source: S,
        set_at: String,
    },
    User {
        id: I,
        title: T,
        set_at: String,
        operation_token: String,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TitleMutationView<'a, I, T, C, S> {
    Automatic {
        claim: &'a C,
        title: &'a T,
        source: &'a S,
        set_at: &'a str,
    },
    User {
        id: &'a I,
        title: &'a T,
        set_at: &'a str,
        operation_token: &'a str,
    },
}

// Rule — Borrow the exact original title mutation values and keep the automatic and user authority variants distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(view => ensures title_mutation_view_rule(mutation, view)))]
pub fn title_mutation_view<I, T, C, S>(
    mutation: &TitleMutationData<I, T, C, S>,
) -> TitleMutationView<'_, I, T, C, S> {
    match mutation {
        TitleMutationData::Automatic {
            claim,
            title,
            source,
            set_at,
        } => TitleMutationView::Automatic {
            claim,
            title,
            source,
            set_at: set_at.as_str(),
        },
        TitleMutationData::User {
            id,
            title,
            set_at,
            operation_token,
        } => TitleMutationView::User {
            id,
            title,
            set_at: set_at.as_str(),
            operation_token: operation_token.as_str(),
        },
    }
}

// Rule — An automatic title keeps its own source; a title set by a user always has the user source.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures title_mutation_source_rule(mutation, user, selected)))]
pub fn title_mutation_source<'a, I, T, C, S>(
    mutation: &'a TitleMutationData<I, T, C, S>,
    user: &'a S,
) -> &'a S {
    match mutation {
        TitleMutationData::Automatic { source, .. } => source,
        TitleMutationData::User { .. } => user,
    }
}

/// What one title change reports, with the answer that a user title gives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TitleOutcomeData<O> {
    Automatic(bool),
    User(O),
}

// Rule — A written automatic title is reported as completed and a written user title as set.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures title_mutation_success_rule(mutation, set, outcome)))]
pub fn title_mutation_success<I, T, C, S, O>(
    mutation: &TitleMutationData<I, T, C, S>,
    set: O,
) -> TitleOutcomeData<O> {
    match mutation {
        TitleMutationData::Automatic { .. } => TitleOutcomeData::Automatic(true),
        TitleMutationData::User { .. } => TitleOutcomeData::User(set),
    }
}

// Rule — A settled change reports its completion or the title that was already set; an open change reports nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures title_settlement_outcome_rule(settlement, already, outcome)))]
pub fn title_settlement_outcome<O>(
    settlement: Settlement,
    already: O,
) -> Option<TitleOutcomeData<O>> {
    match settlement {
        Settlement::Proceed => None,
        Settlement::Automatic(completed) => Some(TitleOutcomeData::Automatic(completed)),
        Settlement::AlreadySet => Some(TitleOutcomeData::User(already)),
    }
}
