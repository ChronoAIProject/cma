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

// formal: core — Only the same operation and its original fence can supply a receipt. | access_gap::key_access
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

// formal: no decision — Reconstruct the issuer's consent guidance from the selected service slugs.
pub(in crate::store) fn guidance(
    lease: &ActiveOpLease,
    row: &Document,
) -> Option<(Vec<String>, Option<String>)> {
    let value = current(lease, row)?;
    if value.get_str("state").ok()? != "missing" {
        return None;
    }
    let services: Vec<String> = bson::deserialize_from_bson(value.get("services")?.clone()).ok()?;
    if services.is_empty()
        || !services.windows(2).all(|pair| pair[0] < pair[1])
        || services
            .iter()
            .any(|slug| slug.trim().is_empty() || slug.chars().any(char::is_control))
    {
        return None;
    }
    let link = value
        .get_str("consent_url")
        .ok()
        .filter(|raw| {
            if raw.len() > 2048 || services.len() > 40 || raw.chars().any(char::is_control) {
                return false;
            }
            let Ok(url) = url::Url::parse(raw) else {
                return false;
            };
            url.scheme() == "https"
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/oauth-consent"
                && url.fragment().is_none()
                && url
                    .query_pairs()
                    .filter_map(|(k, v)| (k == "service").then_some(v))
                    .eq(services.iter().map(String::as_str))
                && url
                    .query_pairs()
                    .filter(|(k, v)| k == "app" && !v.is_empty())
                    .count()
                    == 1
                && url.query_pairs().count() == services.len() + 1
        })
        .map(str::to_owned);
    Some((services, link))
}

// formal: core — Read the current receipt and any valid guidance from this same admission. | access_gap::key_access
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
    // formal: blocked — Select the receipt before attempting its fenced write. | async, MongoDB | Decided by access_gap::key_access. | missing_consent_retries_a_failed_write_and_never_overrides_a_lost_claim
    pub(crate) async fn note_key_access(
        &self,
        ctx: &OperationContext,
        missing: Option<(&[String], Option<&str>)>,
    ) -> Result<bool, SandboxStoreError> {
        record(&self.sandboxes, ctx, false, missing).await
    }

    // formal: blocked — Read the active receipt before reporting a timeout on rollback. | async, MongoDB | Decided by access_gap::key_access and access_gap::access_end. | access_gap_create_deadline_releases_the_only_place_and_a_new_creation_works
    pub(in crate::store) async fn create_access_timeout(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        let row = read(&self.sandboxes, ctx).await?.unwrap_or_default();
        Ok(outcome(&ctx.lease, &row, true) == AccessEnd::TimedOut)
    }
}

// formal: blocked — Check the active operation before interpreting its receipt. | async, MongoDB | Decided by access_gap::key_access. | waiting_survives_a_late_offer_but_never_another_active_operation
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

// formal: blocked — Read the non-secret receipt with its operation at majority before checking identity. | async, MongoDB | Decided by access_gap::key_access. | waiting_survives_a_late_offer_but_never_another_active_operation
async fn read(
    sandboxes: &mongodb::Collection<Document>,
    ctx: &OperationContext,
) -> Result<Option<Document>, SandboxStoreError> {
    let row = sandboxes
        .find_one(doc! {"_id":ctx.sandbox_id.as_str(),"op_lease.op_id":&ctx.lease.op_id})
        .projection(doc! {FIELD:1, "op_lease.op_id":1})
        .read_concern(mongodb::options::ReadConcern::majority())
        .await
        .map_err(|e| SandboxStoreError::Unavailable(e.to_string()))?;
    let active = row
        .as_ref()
        .and_then(|row| row.get_document("op_lease").ok())
        .and_then(|lease| lease.get_str("op_id").ok());
    let action = key_access(KeyObservation::Active {
        expected: &ctx.lease.op_id,
        active,
    });
    match (action, row) {
        (KeyAction::Current, Some(row)) => Ok(Some(row)),
        (KeyAction::Ignore, _) => Ok(None),
        _ => Err(unavailable()),
    }
}

// formal: blocked — Persist the probe under the live attempt before confirming it. | async, MongoDB | Decided by access_gap::key_access. | a_positive_probe_cannot_park_create_when_the_offer_write_fails
pub(in crate::store) async fn remember_offer(
    sandboxes: &mongodb::Collection<Document>,
    ctx: &OperationContext,
) -> Result<bool, SandboxStoreError> {
    record(sandboxes, ctx, true, None).await
}

// formal: blocked — Apply the live executing attempt, database deadline and receipt guards together before checking the match count. | async, MongoDB | Decided by access_gap::key_access and work_schema::numbered_phase::rules::plan. | access_gap_preparation_renews_once_before_reservation_and_never_repeats_a_mint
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
