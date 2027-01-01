//! Validated Mongo projection for durable agent-title coordination.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentTitle, AgentTitleClaim, AgentTitleClaimMode, AgentTitleClaimRequest,
    AgentTitleSource, AgentTitleStoreError, StoredAgentTitle, AGENT_TITLE_CLAIM_SECONDS,
};
use layer2_core::seconds_from_rfc3339;
use mongodb::bson::{doc, Bson, DateTime, Document};

mod claim_data;
pub mod effect;
pub mod mutation;
pub use claim_data::checked_claim_times;
use mutation::rules::{TitleOptionalColumn, TitleProjection};

pub const TITLE: &str = "title";
const SOURCE: &str = "title_source";
const SET_AT: &str = "title_set_at";
const ATTEMPTED: &str = "title_attempted";
const LEASE_HOLDER: &str = "title_lease_holder";
const LEASE_TOKEN: &str = "title_lease_token";
const LEASE_MODE: &str = "title_lease_mode";
const LEASE_ACQUIRED_AT: &str = "title_lease_acquired_at";
const LEASE_EXPIRES_AT: &str = "title_lease_expires_at";
const COMMIT_HOLDER: &str = "title_commit_holder";
const COMMIT_TOKEN: &str = "title_commit_token";
const COMMIT_MODE: &str = "title_commit_mode";
const COMMIT_ACQUIRED_AT: &str = "title_commit_acquired_at";
const COMMIT_EXPIRES_AT: &str = "title_commit_expires_at";

#[derive(Clone)]
pub struct StoredClaim {
    holder: String,
    token: String,
    mode: AgentTitleClaimMode,
    acquired_at: DateTime,
    pub expires_at: DateTime,
}

impl StoredClaim {
    // formal: core — A live claim belongs to a request when holder and token are the same. | Layer 2 claim request | Borrow both credentials of the stored claim and of the request. | agent_title_state::mutation::rules::title_request_identity
    pub fn matches_request(&self, request: &AgentTitleClaimRequest) -> bool {
        mutation::rules::title_request_identity(
            &self.holder,
            &self.token,
            request.holder(),
            request.token(),
        )
    }

    // formal: core — Project the existing BSON millisecond timestamps and compare all claim fields. | BSON DateTime | Read both timestamps as signed milliseconds. | agent_title_state::mutation::rules::claim_identity
    pub fn matches_claim(&self, claim: &AgentTitleClaim) -> bool {
        mutation::rules::claim_identity(&self.identity(), &claim_identity(claim))
    }

    // formal: core — Give the stored claim its five coordinates. | BSON DateTime | Borrow holder and token, map the mode and read both timestamps as signed milliseconds. | agent_title_state::mutation::rules::title_claim_identity_parts
    fn identity(&self) -> mutation::rules::ClaimIdentity<'_> {
        mutation::rules::title_claim_identity_parts(
            &self.holder,
            &self.token,
            self.mode.into(),
            self.acquired_at.timestamp_millis(),
            self.expires_at.timestamp_millis(),
        )
    }

    // formal: blocked — Rebuild the claim of a request from the stored mode and both times. | Layer 2 claim and BSON DateTime | The constructor copies its arguments; the test compares the whole claim for both modes. | title_mutation::a_title_and_its_claim_come_back_with_the_same_source_and_mode
    pub fn to_claim(&self, request: &AgentTitleClaimRequest) -> AgentTitleClaim {
        AgentTitleClaim::acquired(
            request.clone(),
            self.mode,
            self.acquired_at.to_system_time(),
            self.expires_at.to_system_time(),
        )
    }
}

// formal: core — Give the requested claim its five coordinates. | Layer 2 claim and BSON DateTime | Borrow holder and token, map the mode and convert both times as the writer does. | agent_title_state::mutation::rules::title_claim_identity_parts
fn claim_identity(claim: &AgentTitleClaim) -> mutation::rules::ClaimIdentity<'_> {
    mutation::rules::title_claim_identity_parts(
        claim.holder(),
        claim.token(),
        claim.mode().into(),
        DateTime::from_system_time(claim.acquired_at()).timestamp_millis(),
        DateTime::from_system_time(claim.expires_at()).timestamp_millis(),
    )
}

pub struct TitleState {
    pub attempted: bool,
    pub effect: layer2_core::sandbox::AgentTitleEffectState,
    pub retry: crate::title_retry::TitleRetry,
    pub lease: Option<StoredClaim>,
    pub stored: Option<StoredAgentTitle>,
    pub completed_claim: Option<StoredClaim>,
    pub user_commit_token: Option<String>,
}

impl TitleState {
    // formal: core — A title was completed by a claim when the stored completion exists and has the same five coordinates. | Layer 2 claim and BSON DateTime | Pass the optional stored completion and the claim as coordinates. | agent_title_state::mutation::rules::title_completed_claim_matches
    pub fn completed_by(&self, claim: &AgentTitleClaim) -> bool {
        let completed = self.completed_claim.as_ref().map(StoredClaim::identity);
        mutation::rules::title_completed_claim_matches(completed.as_ref(), &claim_identity(claim))
    }
}

// formal: core — Write the first title fields: a title has the user source and the creation time, no title has neither. | Layer 2 Agent title and BSON document | Build the canonical title, parse the selected time and write the selected columns with an empty lease and completion. | agent_title_state::mutation::rules::initial_title_metadata
pub fn initial_title_fields(agent: &Agent) -> Result<Document, SandboxStoreError> {
    let title = agent
        .title
        .as_ref()
        .map(|value| AgentTitle::new(value.clone()))
        .transpose()
        .map_err(|_| SandboxStoreError::Corrupt("agent title is not canonical".into()))?;
    let metadata = mutation::rules::initial_title_metadata(
        title.as_ref().map(AgentTitle::as_str),
        &agent.created_at,
    );
    if metadata
        .set_at
        .is_some_and(|set_at| seconds_from_rfc3339(set_at).is_none())
    {
        return Err(SandboxStoreError::Corrupt(
            "agent title timestamp is invalid".into(),
        ));
    }
    Ok(doc! {
        TITLE: optional_string(metadata.title),
        SOURCE: optional_string(metadata.source),
        SET_AT: optional_string(metadata.set_at),
        ATTEMPTED: false,
        claim_data::REGENERATION_LEASE: Bson::Null,
        LEASE_HOLDER: Bson::Null,
        LEASE_TOKEN: Bson::Null,
        LEASE_MODE: Bson::Null,
        LEASE_ACQUIRED_AT: Bson::Null,
        LEASE_EXPIRES_AT: Bson::Null,
        COMMIT_HOLDER: Bson::Null,
        COMMIT_TOKEN: Bson::Null,
        COMMIT_MODE: Bson::Null,
        COMMIT_ACQUIRED_AT: Bson::Null,
        COMMIT_EXPIRES_AT: Bson::Null,
    })
}

// formal: core — Remove every title field from an ordinary Agent replacement. | BSON document | Remove each selected name from the document. | agent_title_state::mutation::rules::retained_title_fields
pub fn preserve_title_fields(replacement: &mut Document) {
    for field in mutation::rules::retained_title_fields() {
        replacement.remove(field);
    }
}

// formal: core — Write the title of the Agent, or null without one. | BSON value | Borrow the optional title. | agent_title_state::mutation::rules::title_optional_text
pub fn record_title_value(agent: &Agent) -> Bson {
    optional_string(agent.title.as_deref())
}

// formal: core — Construct the canonical title and require the proved projection, source, authority, commit token and attempted lease checks on the stored columns. | BSON document and Layer 2 Agent title | Decode the original columns and pass their values; every refusal is the fixed Corrupt error. | agent_title_state::mutation::rules::stored_title_authorized
pub fn read_title_state(
    document: &Document,
    agent: &Agent,
) -> Result<TitleState, AgentTitleStoreError> {
    use mutation::rules::{
        stored_title_authorized, title_attempt_recorded, title_attempted_lease,
        title_empty_metadata, title_projection_matches, title_set_at, title_stored_source,
        title_user_token,
    };

    let projection = projected_title(document.get(TITLE));
    if !title_projection_matches(agent.title.as_deref(), projection) {
        return corrupt();
    }

    let attempted = title_attempt_recorded(flag_column(document.get(ATTEMPTED)))
        .map_err(|()| AgentTitleStoreError::Corrupt)?;
    let lease = read_claim(document, ClaimFields::lease())?;
    let (completed_claim, user_commit_token) = read_commit(document)?;
    let source = optional_stored_string(document, SOURCE)?;
    let set_at = optional_stored_string(document, SET_AT)?;
    let stored = match agent.title.as_ref() {
        None => {
            if !title_empty_metadata(
                source.is_some(),
                set_at.is_some(),
                completed_claim.is_some(),
                user_commit_token.is_some(),
            ) {
                return corrupt();
            }
            None
        }
        Some(value) => {
            let title =
                AgentTitle::new(value.clone()).map_err(|_| AgentTitleStoreError::Corrupt)?;
            let source = AgentTitleSource::from(
                title_stored_source(source.as_deref())
                    .map_err(|()| AgentTitleStoreError::Corrupt)?,
            );
            let set_at = title_set_at(set_at.as_deref(), &agent.created_at);
            if seconds_from_rfc3339(set_at).is_none() {
                return corrupt();
            }
            if !stored_title_authorized(
                source.into(),
                attempted,
                lease.is_some(),
                completed_claim.as_ref().map(|claim| claim.mode.into()),
            ) {
                return corrupt();
            }
            Some(StoredAgentTitle {
                agent_id: agent.id.clone(),
                title,
                source,
                set_at: set_at.to_owned(),
            })
        }
    };
    let user_commit_token = title_user_token(
        stored.as_ref().map(|title| title.source.into()),
        user_commit_token,
    )
    .map_err(|()| AgentTitleStoreError::Corrupt)?;
    let lease = lease.or(claim_data::regeneration_lease(document, stored.as_ref())?);
    if !title_attempted_lease(lease.is_some(), attempted) {
        return corrupt();
    }
    Ok(TitleState {
        attempted,
        effect: effect::read(document)?,
        retry: crate::title_retry::read(document)?,
        lease,
        stored,
        completed_claim,
        user_commit_token,
    })
}

// formal: core — Write the claim's retry fields, the attempt marker and the lease in its place. | BSON document | Join the retry fields and the marker with the checked lease write. | agent_title_state::mutation::rules::title_lease_namespace
pub fn claim_fields(claim: &AgentTitleClaim, regenerating: bool) -> Document {
    let mut fields = crate::title_retry::claim_fields(claim);
    fields.insert(ATTEMPTED, true);
    claim_data::write_lease(&mut fields, claim, regenerating);
    fields
}

// formal: core — Find a lease in the top-level columns or below the regeneration field. | BSON document | Encode the claim and prefix its keys with the selected parent. | agent_title_state::mutation::rules::title_lease_namespace
pub fn lease_filter(claim: &AgentTitleClaim, regenerating: bool) -> Document {
    let mut filter = Document::new();
    insert_claim(&mut filter, ClaimFields::lease(), claim);
    claim_data::lease_filter(filter, regenerating)
}

// formal: core — Write an automatic completion and settle retries unless the title is an ordinary fallback. | Layer 2 claim and BSON document | Pass the source and the terminal mark of the claim, clear the lease and keep the claim as completion. | agent_title_state::mutation::rules::title_completion_settled
pub fn automatic_completion_fields(
    claim: &AgentTitleClaim,
    title: &AgentTitle,
    source: AgentTitleSource,
    set_at: &str,
) -> Document {
    let mut fields = completed_fields(title, source, set_at, claim.token());
    fields.insert(
        "title_settled",
        mutation::rules::title_completion_settled(source.into(), claim.terminal_fallback()),
    );
    clear_claim(&mut fields, ClaimFields::lease());
    fields.insert(claim_data::REGENERATION_LEASE, Bson::Null);
    insert_claim(&mut fields, ClaimFields::commit(), claim);
    fields
}

// formal: core — Write the title of a user with the operation token and clear the lease and the completion. | BSON document | Write the selected columns, clear both claims, then write the token. | agent_title_state::mutation::rules::title_completion_metadata
pub fn user_completion_fields(title: &AgentTitle, set_at: &str, operation_token: &str) -> Document {
    let mut fields = completed_fields(title, AgentTitleSource::User, set_at, operation_token);
    clear_claim(&mut fields, ClaimFields::lease());
    fields.insert(claim_data::REGENERATION_LEASE, Bson::Null);
    clear_claim(&mut fields, ClaimFields::commit());
    fields.insert(COMMIT_TOKEN, operation_token);
    fields
}

// formal: core — Write title, source name, time and token under their stored names. | BSON document | Write the four selected columns in their order. | agent_title_state::mutation::rules::title_completion_metadata
fn completed_fields(
    title: &AgentTitle,
    source: AgentTitleSource,
    set_at: &str,
    token: &str,
) -> Document {
    let metadata =
        mutation::rules::title_completion_metadata(title.as_str(), source.into(), set_at, token);
    doc! {
        (metadata.title_field): metadata.title,
        (metadata.source_field): metadata.source,
        (metadata.set_at_field): metadata.set_at,
        (metadata.token_field): metadata.token,
    }
}

use mutation::rules::ClaimFields;

impl ClaimFields {
    // formal: core — Name the five columns of the lease. | Stored column names | Ask for the lease names. | agent_title_state::mutation::rules::title_claim_field_names
    fn lease() -> Self {
        mutation::rules::title_claim_field_names(false)
    }

    // formal: core — Name the five columns of the completion. | Stored column names | Ask for the completion names. | agent_title_state::mutation::rules::title_claim_field_names
    fn commit() -> Self {
        mutation::rules::title_claim_field_names(true)
    }
}

// formal: core — Read a lease; a token alone is corrupt. | BSON document | Read the five columns as a lease. | agent_title_state::mutation::rules::title_claim_columns
fn read_claim(
    document: &Document,
    fields: ClaimFields,
) -> Result<Option<StoredClaim>, AgentTitleStoreError> {
    read_claim_record(document, fields, false).map(|(claim, _)| claim)
}

// formal: core — Read a completion; a token alone belongs to a user title. | BSON document | Read the five columns as a completion. | agent_title_state::mutation::rules::title_claim_columns
fn read_commit(
    document: &Document,
) -> Result<(Option<StoredClaim>, Option<String>), AgentTitleStoreError> {
    read_claim_record(document, ClaimFields::commit(), true)
}

// formal: core — Read five optional columns as nothing, a user token or a complete claim. | BSON document | Read each column by its type and pass the values unchanged; every refusal is the fixed Corrupt error. | agent_title_state::mutation::rules::title_claim_columns
fn read_claim_record(
    document: &Document,
    fields: ClaimFields,
    completion: bool,
) -> Result<(Option<StoredClaim>, Option<String>), AgentTitleStoreError> {
    use mutation::rules::{title_claim_columns, TitleClaimColumns, TitleClaimRecord};
    let columns = TitleClaimColumns {
        holder: optional_stored_string(document, fields.holder)?,
        token: optional_stored_string(document, fields.token)?,
        mode: optional_stored_string(document, fields.mode)?,
        acquired: optional_datetime(document, fields.acquired_at)?,
        expires: optional_datetime(document, fields.expires_at)?,
    };
    match title_claim_columns(completion, columns).map_err(|()| AgentTitleStoreError::Corrupt)? {
        TitleClaimRecord::Absent => Ok((None, None)),
        TitleClaimRecord::UserToken(token) => Ok((None, Some(token))),
        TitleClaimRecord::Claim {
            holder,
            token,
            mode,
            acquired,
            expires,
        } => checked_stored_claim(holder, token, mode, acquired, expires)
            .map(|claim| (Some(claim), None)),
    }
}

// formal: core — Accept a stored claim with bounded credentials, the fixed lease time and a known mode. | BSON DateTime | Read both timestamps as signed milliseconds and pass the fixed lease time. | agent_title_state::mutation::rules::title_stored_claim_mode
fn checked_stored_claim(
    holder: String,
    token: String,
    mode: String,
    acquired_at: DateTime,
    expires_at: DateTime,
) -> Result<StoredClaim, AgentTitleStoreError> {
    use mutation::rules::title_stored_claim_mode;
    let span = i64::try_from(AGENT_TITLE_CLAIM_SECONDS * 1_000)
        .map_err(|_| AgentTitleStoreError::Corrupt)?;
    let mode = title_stored_claim_mode(
        &holder,
        &token,
        &mode,
        acquired_at.timestamp_millis(),
        expires_at.timestamp_millis(),
        span,
    )
    .ok_or(AgentTitleStoreError::Corrupt)?;
    Ok(StoredClaim {
        holder,
        token,
        mode: mode.into(),
        acquired_at,
        expires_at,
    })
}

// formal: core — Write the five columns of a claim in their order. | BSON document and DateTime | Write text as string and milliseconds as DateTime. | agent_title_state::mutation::rules::title_claim_write_plan
fn insert_claim(document: &mut Document, fields: ClaimFields, claim: &AgentTitleClaim) {
    use mutation::rules::ClaimFieldValue;
    for (field, value) in mutation::rules::title_claim_write_plan(fields, claim_identity(claim)) {
        let encoded = match value {
            ClaimFieldValue::Text(text) => Bson::String(text.to_owned()),
            ClaimFieldValue::Millis(millis) => Bson::DateTime(DateTime::from_millis(millis)),
        };
        document.insert(field, encoded);
    }
}

// formal: core — Clear the five columns of a claim in their order. | BSON document | Write null to each selected name. | agent_title_state::mutation::rules::title_claim_field_order
fn clear_claim(document: &mut Document, fields: ClaimFields) {
    for field in mutation::rules::title_claim_field_order(fields) {
        document.insert(field, Bson::Null);
    }
}

// formal: core — Read an optional text column; a value of another type is corrupt. | BSON document | Pass the column by its stored type. | agent_title_state::mutation::rules::title_optional_column
fn optional_stored_string(
    document: &Document,
    field: &str,
) -> Result<Option<String>, AgentTitleStoreError> {
    mutation::rules::title_optional_column(text_column(document.get(field)))
        .map_err(|()| AgentTitleStoreError::Corrupt)
}

// formal: core — Read an optional time column; a value of another type is corrupt. | BSON document | Pass the column by its stored type. | agent_title_state::mutation::rules::title_optional_column
fn optional_datetime(
    document: &Document,
    field: &str,
) -> Result<Option<DateTime>, AgentTitleStoreError> {
    mutation::rules::title_optional_column(time_column(document.get(field)))
        .map_err(|()| AgentTitleStoreError::Corrupt)
}

// BSON declares the stored value, so the verifier cannot see it. Each function below names the type
// of one column and borrows or copies its payload; the rules decide what the type means.
// formal: blocked — Name the type of the stored title and borrow its text. | BSON value | The verifier does not see the value; the test stores every BSON type in the column. | title_mutation::each_stored_type_is_read_by_its_column
fn projected_title(stored: Option<&Bson>) -> TitleProjection<'_> {
    match stored {
        None => TitleProjection::Missing,
        Some(Bson::Null) => TitleProjection::Null,
        Some(Bson::String(value)) => TitleProjection::Text(value),
        Some(_) => TitleProjection::Other,
    }
}

// formal: blocked — Name the type of a flag column and copy the flag; a null is no flag. | BSON value | The verifier does not see the value; the test stores every BSON type in the column. | title_mutation::each_stored_type_is_read_by_its_column
fn flag_column(stored: Option<&Bson>) -> TitleOptionalColumn<bool> {
    match stored {
        None => TitleOptionalColumn::Absent,
        Some(Bson::Boolean(value)) => TitleOptionalColumn::Value(*value),
        Some(_) => TitleOptionalColumn::Malformed,
    }
}

// formal: blocked — Name the type of a text column and copy the text. | BSON value | The verifier does not see the value; the test stores every BSON type in the column. | title_mutation::each_stored_type_is_read_by_its_column
fn text_column(stored: Option<&Bson>) -> TitleOptionalColumn<String> {
    match stored {
        None | Some(Bson::Null) => TitleOptionalColumn::Absent,
        Some(Bson::String(value)) => TitleOptionalColumn::Value(value.clone()),
        Some(_) => TitleOptionalColumn::Malformed,
    }
}

// formal: blocked — Name the type of a time column and copy the time. | BSON value | The verifier does not see the value; the test stores every BSON type in the column. | title_mutation::each_stored_type_is_read_by_its_column
fn time_column(stored: Option<&Bson>) -> TitleOptionalColumn<DateTime> {
    match stored {
        None | Some(Bson::Null) => TitleOptionalColumn::Absent,
        Some(Bson::DateTime(value)) => TitleOptionalColumn::Value(*value),
        Some(_) => TitleOptionalColumn::Malformed,
    }
}

// formal: core — Write a text, or null without one. | BSON value | Turn the selected value into its BSON type. | agent_title_state::mutation::rules::title_optional_text
fn optional_string(value: Option<&str>) -> Bson {
    use mutation::rules::TitleOptionalText;
    match mutation::rules::title_optional_text(value) {
        TitleOptionalText::Text(value) => Bson::from(value),
        TitleOptionalText::Null => Bson::Null,
    }
}

// formal: no decision — Return the fixed retained-record corruption error.
fn corrupt<T>() -> Result<T, AgentTitleStoreError> {
    Err(AgentTitleStoreError::Corrupt)
}
