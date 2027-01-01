//! MongoDB query fields and retained allocation usage records.
use crate::{
    sandbox_usage::{SandboxUsage, UsageEvent},
    usage_store_rules::{
        usage_event_matches, usage_event_record_plan, usage_state_matches, usage_state_record_plan,
        DecodedEventQuery, EventQueryIdentity, StateQueryIdentity,
    },
};
use cma_kit_mongo::{read_record, record_bson, signed};
use mongodb::bson::{doc, Document};

// formal: core — Project the original usage ID, owner and signed revision into the existing BSON record. | usage_store_rules::usage_state_record_plan
pub fn state_document(state: &SandboxUsage, version: i64) -> Result<Document, String> {
    state_record(state, version).map(|(document, _)| document)
}

// formal: core — Keep the expected query identity and the BSON write on the same signed revision. | usage_store_rules::usage_state_record_plan
fn state_record(
    state: &SandboxUsage,
    version: i64,
) -> Result<(Document, (&str, &str, i64)), String> {
    let id = state.sandbox_id.as_str();
    let owner = state.owner.as_str();
    let revision = signed(state.revision, "usage revision")?;
    let plan = usage_state_record_plan(id, owner, revision, version);
    let document = doc! {
        "_id": plan.id, "owner": plan.owner,
        "document_schema_version": plan.schema,
        "revision": plan.revision,
        "record": record_bson(state)?,
    };
    Ok((document, (plan.id, plan.owner, plan.revision)))
}

// formal: core — Preserve the initial scalar delivery flag and encode the actual signed event revision and interval. | usage_store_rules::usage_event_record_plan
pub fn event_document(event: &UsageEvent, version: i64) -> Result<Document, String> {
    event_record(event, version).map(|(document, _, _)| document)
}

// formal: core — Encode the original BSON event and retain its signed query values for read validation. | usage_store_rules::usage_event_record_plan
fn event_record(
    event: &UsageEvent,
    version: i64,
) -> Result<(Document, String, (i64, i64, i64)), String> {
    let key = event.transaction_id();
    let revision = signed(event.revision, "usage revision")?;
    let start = signed(event.started_at, "usage start")?;
    let end = signed(event.ended_at, "usage end")?;
    let plan = usage_event_record_plan(
        DecodedEventQuery {
            key: &key,
            sandbox: event.sandbox_id.as_str(),
            owner: event.owner.as_str(),
            revision,
            start,
            end,
        },
        version,
    );
    let document = doc! {
        "_id": plan.query.key, "sandbox_id": plan.query.sandbox,
        "owner": plan.query.owner, "document_schema_version": plan.schema,
        "revision": plan.query.revision,
        "started_at": plan.query.start,
        "ended_at": plan.query.end,
        "billing_delivered": plan.delivered,
        "billing_retry_at": plan.retry_at, "billing_lease_until": plan.lease_until,
        "record": record_bson(event)?,
    };
    let fields = (plan.query.revision, plan.query.start, plan.query.end);
    Ok((document, key, fields))
}

// formal: core — Re-encode through the original BSON codec, then bind the actual query fields to the decoded usage state. | usage_store_rules::usage_state_matches
pub fn read_state(document: &Document, version: i64) -> Result<SandboxUsage, String> {
    let state: SandboxUsage = read_record(document, version)?;
    // Keep the original encoding refusal before the query field comparison.
    let (_, identity) = state_record(&state, version)?;
    let stored = StateQueryIdentity {
        id: document.get_str("_id").ok(),
        owner: document.get_str("owner").ok(),
        revision: document.get_i64("revision").ok(),
    };
    if !usage_state_matches(&stored, identity) {
        return Err("usage query fields disagree with record".into());
    }
    Ok(state)
}

// formal: core — Re-encode the retained ledger event before checking its actual identity and half-open interval fields. | usage_store_rules::usage_event_matches
pub fn read_event(document: &Document, version: i64) -> Result<UsageEvent, String> {
    let event: UsageEvent = read_record(document, version)?;
    let (_, key, (revision, start, end)) = event_record(&event, version)?;
    let stored = EventQueryIdentity {
        key: document.get_str("_id").ok(),
        sandbox: document.get_str("sandbox_id").ok(),
        owner: document.get_str("owner").ok(),
        revision: document.get_i64("revision").ok(),
        start: document.get_i64("started_at").ok(),
        end: document.get_i64("ended_at").ok(),
    };
    let decoded = DecodedEventQuery {
        key: &key,
        sandbox: event.sandbox_id.as_str(),
        owner: event.owner.as_str(),
        revision,
        start,
        end,
    };
    if !usage_event_matches(&stored, &decoded) {
        return Err("usage event query fields disagree with record".into());
    }
    Ok(event)
}
