//! Non-secret evidence of the key step for the current lifecycle operation.
use super::{
    sandbox_phase_filter, ActiveOpLease, OpExecPhase, OperationContext, SandboxStoreError,
};
use crate::store::MongoSandboxStore;
use cma_auth::access_gap::{key_access, AccessEnd, KeyAction, KeyObservation, KeyOperation};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use mongodb::bson::{self, doc, Document};

const FIELD: &str = "op_key_access";

// formal: no decision — Return the same temporary error as a failed offer check.
fn unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("owner access check unavailable".into())
}

// formal: no decision — An operation keeps its admission identity across worker takeover.
fn marker(lease: &ActiveOpLease, state: &str) -> Document {
    doc! { "op_id": &lease.op_id, "origin": lease.originating_fence().to_string(), "state": state }
}

// formal: no decision — Reserve the dispatch and retire any pre-dispatch wait in the same write.
pub(in crate::store) fn reserve(lease: &ActiveOpLease) -> Document {
    doc! { FIELD: marker(lease,"reserved") }
}

// formal: blocked — Identify a receipt from this admission. | cross-crate call | cma-auth proves access_gap::key_access. CMA passes the operation, the original fence from cma-sandbox-domain lease::ActiveOpLease::originating_fence and both recorded values. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_access_tests::waiting_survives_a_late_offer_but_never_another_active_operation
fn current<'a>(lease: &ActiveOpLease, row: &'a Document) -> Option<&'a Document> {
    let value = row.get_document(FIELD).ok()?;
    let action = key_access(KeyObservation::Identity {
        operation: &lease.op_id,
        origin: &lease.originating_fence().to_string(),
        recorded_operation: value.get_str("op_id").ok(),
        recorded_origin: value.get_str("origin").ok(),
    });
    (action == KeyAction::Current).then_some(value)
}

// formal: blocked — Read the names on a current missing receipt before looking up its optional link. | cross-crate call | cma-auth proves access_gap::key_access for the operation and origin in KeyObservation::Identity and consent_guidance::consent_destination for the current receipt, state and name facts. consent_guidance::stored_name_order checks every adjacent comparison in BSON order. | store::agent_receiver_pause::replacement_tests::stored_guidance_keeps_the_names_when_url_parsing_would_strip_a_control
pub(in crate::store) fn guidance(
    lease: &ActiveOpLease,
    row: &Document,
) -> Option<(Vec<String>, Option<String>)> {
    use cma_auth::consent_guidance::{
        consent_destination, stored_name_order, LinkAction, LinkRequest, Names,
    };
    let value = current(lease, row);
    let receipt = LinkRequest::Receipt {
        current: value.is_some(),
        missing: value.and_then(|d| d.get_str("state").ok()) == Some("missing"),
    };
    let (LinkAction::ReadNames, Some(value)) = (consent_destination(None, receipt), value) else {
        return None;
    };
    let services: Vec<String> = bson::deserialize_from_bson(value.get("services")?.clone()).ok()?;
    let pairs: Vec<_> = services
        .windows(2)
        .map(|pair| pair[0].cmp(&pair[1]))
        .collect();
    let names = LinkRequest::Services {
        names: Names {
            count: services.len(),
            blank: services.iter().any(|s| s.trim().is_empty()),
            control: services.iter().any(|s| s.chars().any(char::is_control)),
        },
        increasing: stored_name_order(&pairs),
    };
    if consent_destination(None, names) != LinkAction::ReadLink {
        return None;
    }
    let link = value
        .get_str("consent_url")
        .ok()
        .and_then(|raw| stored_link(raw, &services));
    Some((services, link))
}

// formal: blocked — Check the original text before parsing and keep only the exact app and ordered services. | cross-crate call | cma-auth proves consent_guidance::consent_destination and consent_guidance::consent_parameter. CMA passes the raw text facts, URL parts, stored names, decoded service values in query order and app and pair counts. | store::agent_receiver_pause::replacement_tests::stored_guidance_keeps_the_names_when_url_parsing_would_strip_a_control
fn stored_link(raw: &str, services: &[String]) -> Option<String> {
    use cma_auth::consent_guidance::{
        consent_destination, consent_parameter, Destination, LinkAction, LinkRequest, QueryField,
    };
    let length = LinkRequest::Length {
        bytes: raw.len(),
        stored_names: Some(services.len()),
    };
    if consent_destination(None, length) != LinkAction::CheckText {
        return None;
    }
    let text = LinkRequest::Text {
        stored: true,
        control: raw.chars().any(char::is_control),
        whitespace: false,
    };
    if consent_destination(None, text) != LinkAction::Parse {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    let destination = Destination {
        https: url.scheme() == "https",
        host: url.host_str().is_some(),
        username: !url.username().is_empty(),
        password: url.password().is_some(),
    };
    let linked: Vec<String> = url
        .query_pairs()
        .filter(|(k, v)| consent_parameter(k, v) == QueryField::Service)
        .map(|(_, value)| value.into_owned())
        .collect();
    let request = LinkRequest::Stored {
        names: services,
        services: &linked,
        path: url.path() == "/oauth-consent",
        fragment: url.fragment().is_some(),
        apps: url
            .query_pairs()
            .filter(|(k, v)| consent_parameter(k, v) == QueryField::Application)
            .count(),
        pairs: url.query_pairs().count(),
    };
    (consent_destination(Some(destination), request) == LinkAction::Use).then(|| raw.to_owned())
}

// formal: blocked — Interpret the current receipt at rollback. | cross-crate call | cma-auth proves access_gap::key_access. CMA passes the state, Revive and deadline flags and the guidance result from consent_guidance::consent_destination. The rule uses access_gap::access_end. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_access_tests::access_gap_revive_pauses_with_the_same_home_and_conversation_and_can_be_retried
pub(in crate::store) fn outcome(
    lease: &ActiveOpLease,
    row: &Document,
    deadline: bool,
) -> AccessEnd {
    let state = current(lease, row).and_then(|value| value.get_str("state").ok());
    let decide = |guidance| {
        key_access(KeyObservation::Outcome {
            state,
            revive: lease.op_kind == MajorOpKind::ReviveSandbox,
            guidance,
            deadline,
        })
    };
    match decide(None) {
        KeyAction::ReadGuidance => match decide(Some(guidance(lease, row).is_some())) {
            KeyAction::End(end) => end,
            _ => AccessEnd::Ordinary,
        },
        KeyAction::End(end) => end,
        _ => AccessEnd::Ordinary,
    }
}

impl MongoSandboxStore {
    // formal: blocked — Select the receipt before attempting its fenced write. | async, MongoDB | Decided by access_gap::key_access. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_access_tests::missing_consent_retries_a_failed_write_and_never_overrides_a_lost_claim
    pub(crate) async fn note_key_access(
        &self,
        ctx: &OperationContext,
        missing: Option<(&[String], Option<&str>)>,
    ) -> Result<bool, SandboxStoreError> {
        record(&self.sandboxes, ctx, false, missing).await
    }

    // formal: blocked — Read the active receipt before reporting a timeout on rollback. | async, MongoDB | Decided by access_gap::key_access and access_gap::access_end. | sandbox::worker_tests::native_pool_tests::admission_conflict::access_gap_create_deadline_releases_the_only_place_and_a_new_creation_works
    pub(in crate::store) async fn create_access_timeout(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        let row = read(&self.sandboxes, ctx).await?.unwrap_or_default();
        Ok(outcome(&ctx.lease, &row, true) == AccessEnd::TimedOut)
    }
}

// formal: blocked — Check the active operation before interpreting its receipt. | async, MongoDB | Decided by access_gap::key_access. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_access_tests::waiting_survives_a_late_offer_but_never_another_active_operation
pub(in crate::store) async fn confirmed(
    sandboxes: &mongodb::Collection<Document>,
    ctx: &OperationContext,
) -> Result<bool, SandboxStoreError> {
    let row = read(sandboxes, ctx).await?;
    let state = row
        .as_ref()
        .and_then(|row| current(&ctx.lease, row))
        .and_then(|value| value.get_str("state").ok());
    match key_access(KeyObservation::Confirmation { state }) {
        KeyAction::Offered => Ok(true),
        KeyAction::Off => Ok(false),
        _ => Err(unavailable()),
    }
}

// formal: no decision — Read only the operation's non-secret receipt.
async fn read(
    sandboxes: &mongodb::Collection<Document>,
    ctx: &OperationContext,
) -> Result<Option<Document>, SandboxStoreError> {
    sandboxes
        .find_one(doc! {"_id":ctx.sandbox_id.as_str(),"op_lease.op_id":&ctx.lease.op_id})
        .projection(doc! {FIELD:1})
        .read_concern(mongodb::options::ReadConcern::majority())
        .await
        .map_err(|e| SandboxStoreError::Unavailable(e.to_string()))
}

// formal: blocked — Persist the probe under the live attempt before confirming it. | async, MongoDB | Decided by access_gap::key_access. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_access_tests::a_positive_probe_cannot_park_create_when_the_offer_write_fails
pub(in crate::store) async fn remember_offer(
    sandboxes: &mongodb::Collection<Document>,
    ctx: &OperationContext,
) -> Result<bool, SandboxStoreError> {
    record(sandboxes, ctx, true, None).await
}

// formal: blocked — Apply the live executing attempt, database deadline and receipt guards together before checking the match count. | async, MongoDB | Decided by access_gap::key_access and work_schema::numbered_phase::rules::plan and cma-sandbox-domain lease::ActiveOpLease::originating_fence. | sandbox::worker_tests::native_pool_tests::admission_conflict::access_gap_preparation_renews_once_before_reservation_and_never_repeats_a_mint
async fn record(
    sandboxes: &mongodb::Collection<Document>,
    ctx: &OperationContext,
    offered: bool,
    missing: Option<(&[String], Option<&str>)>,
) -> Result<bool, SandboxStoreError> {
    let operation = match ctx.lease.op_kind {
        MajorOpKind::ReviveSandbox => KeyOperation::Revive,
        MajorOpKind::ProvisionSandbox => KeyOperation::Provision,
        MajorOpKind::ClaimPreparedSandbox => KeyOperation::ClaimPrepared,
        _ => KeyOperation::Other,
    };
    let action = key_access(KeyObservation::Write {
        operation,
        offered,
        missing: missing.is_some(),
    });
    let KeyAction::Record {
        status,
        state,
        before,
        reserved,
        protected,
        require_lease,
    } = action
    else {
        return match action {
            KeyAction::Ignore => Ok(false),
            _ => Err(unavailable()),
        };
    };
    let phase = sandbox_phase_filter(status, ctx, OpExecPhase::Executing, require_lease)?;
    let mut filter = doc! { "$and": [
        phase,
        {"$expr":{before:[{"$toLong":"$$NOW"},"$op_lease.deadline_at_ms"]}},
        { FIELD: { "$ne": marker(&ctx.lease,reserved) }},
    ]};
    if let Some(protected) = protected {
        filter.insert(FIELD, doc! { "$ne": marker(&ctx.lease,protected) });
    }
    let mut value = marker(&ctx.lease, state);
    if let Some((services, link)) = missing {
        value.insert("services", services.to_vec());
        if let Some(link) = link {
            value.insert("consent_url", link);
        }
    }
    let result = sandboxes
        .update_one(filter, doc! { "$set": { FIELD:value } })
        .await
        .map_err(|e| SandboxStoreError::Unavailable(e.to_string()))?;
    match key_access(KeyObservation::Matched {
        count: result.matched_count,
    }) {
        KeyAction::Saved => Ok(true),
        KeyAction::Ignore => Ok(false),
        _ => Err(unavailable()),
    }
}
