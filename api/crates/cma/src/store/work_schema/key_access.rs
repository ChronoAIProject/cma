//! Non-secret evidence of the key step for the current lifecycle operation.
use super::{sandbox_phase_filter, ActiveOpLease, OpExecPhase, OperationContext, SandboxStoreError};
use crate::store::MongoSandboxStore;
use cma_auth::access_gap::{access_end, AccessEnd};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use mongodb::bson::{self, doc, Document};

const FIELD: &str = "op_key_access";

// formal: no decision — An operation keeps its admission identity across worker takeover.
fn marker(lease: &ActiveOpLease, state: &str) -> Document {
    doc! { "op_id": &lease.op_id, "origin": lease.originating_fence().to_string(), "state": state }
}

// formal: no decision — Reserve the dispatch and retire any pre-dispatch wait in the same write.
pub(in crate::store) fn reserve(lease: &ActiveOpLease) -> Document {
    doc! { FIELD: marker(lease,"reserved") }
}

// formal: no decision — Decode only this admission's marker and never carry it to a successor.
fn current<'a>(lease: &ActiveOpLease, row: &'a Document) -> Option<&'a Document> {
    let value = row.get_document(FIELD).ok()?;
    (value.get_str("op_id").ok()? == lease.op_id
        && value.get_str("origin").ok()? == lease.originating_fence().to_string())
    .then_some(value)
}

// formal: blocked — Read the names on a current missing receipt before looking up its optional link. | cross-crate call | cma-auth proves access_gap::key_access for the operation and origin in KeyObservation::Identity and consent_guidance::consent_destination for the current receipt, state and name facts. | store::agent_receiver_pause::replacement_tests::stored_guidance_keeps_the_names_when_url_parsing_would_strip_a_control
pub(in crate::store) fn guidance(
    lease: &ActiveOpLease,
    row: &Document,
) -> Option<(Vec<String>, Option<String>)> {
    use cma_auth::consent_guidance::{consent_destination, LinkAction, LinkRequest, Names};
    let value = current(lease, row);
    let receipt = LinkRequest::Receipt {
        current: value.is_some(),
        missing: value.and_then(|d| d.get_str("state").ok()) == Some("missing"),
    };
    let (LinkAction::ReadNames, Some(value)) = (consent_destination(None, receipt), value) else {
        return None;
    };
    let services: Vec<String> = bson::deserialize_from_bson(value.get("services")?.clone()).ok()?;
    let names = LinkRequest::Services {
        names: Names {
            count: services.len(),
            blank: services.iter().any(|s| s.trim().is_empty()),
            control: services.iter().any(|s| s.chars().any(char::is_control)),
        },
        increasing: services.windows(2).all(|pair| pair[0] < pair[1]),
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

// formal: core — Only the terminal receipt of the same operation can name an access refusal. | access_gap::access_end
pub(in crate::store) fn outcome(
    lease: &ActiveOpLease,
    row: &Document,
    deadline: bool,
) -> AccessEnd {
    let waiting =
        current(lease, row).and_then(|value| value.get_str("state").ok()) == Some("waiting");
    let missing = lease.op_kind == MajorOpKind::ReviveSandbox && guidance(lease, row).is_some();
    access_end(waiting, missing, deadline)
}

impl MongoSandboxStore {
    // formal: core — Record a waiting or refused key step under the same live attempt as preparation. | work_schema::numbered_phase::rules::plan
    pub(crate) async fn note_key_access(
        &self,
        ctx: &OperationContext,
        missing: Option<(&[String], Option<&str>)>,
    ) -> Result<bool, SandboxStoreError> {
        let state = if missing.is_some() {
            "missing"
        } else {
            "waiting"
        };
        record(&self.sandboxes, ctx, state, missing).await
    }

    // formal: core — The rollback fence freezes the marker before either terminal publication or replay. | access_gap::access_end
    pub(in crate::store) async fn create_access_timeout(
        &self,
        ctx: &OperationContext,
    ) -> Result<bool, SandboxStoreError> {
        let row = read(&self.sandboxes, ctx).await?;
        Ok(row.is_some_and(|row| outcome(&ctx.lease, &row, true) == AccessEnd::TimedOut))
    }
}

// formal: no decision — Only a positive receipt or wait for this same operation survives a new attempt.
pub(in crate::store) async fn confirmed(
    sandboxes: &mongodb::Collection<Document>,
    ctx: &OperationContext,
) -> Result<bool, SandboxStoreError> {
    let row = read(sandboxes, ctx).await?;
    let receipt = row.as_ref().and_then(|v| current(&ctx.lease, v));
    Ok(matches!(
        receipt.and_then(|v| v.get_str("state").ok()),
        Some("waiting" | "offered")
    ))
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

// formal: no decision — A positive probe survives a temporary renewal fault without changing the deadline text.
pub(in crate::store) async fn remember_offer(
    sandboxes: &mongodb::Collection<Document>,
    ctx: &OperationContext,
) -> Result<bool, SandboxStoreError> {
    record(sandboxes, ctx, "offered", None).await
}

// formal: core — Fence every pre-dispatch receipt with the same live attempt and deadline. | work_schema::numbered_phase::rules::plan
async fn record(
    sandboxes: &mongodb::Collection<Document>,
    ctx: &OperationContext,
    state: &str,
    missing: Option<(&[String], Option<&str>)>,
) -> Result<bool, SandboxStoreError> {
    let status = match ctx.lease.op_kind {
        MajorOpKind::ReviveSandbox => "reviving",
        MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox if state != "missing" => {
            "provisioning"
        }
        _ => return Ok(false),
    };
    let phase = sandbox_phase_filter(status, ctx, OpExecPhase::Executing, true)?;
    let mut filter = doc! { "$and": [
        phase,
        {"$expr":{"$lt":[{"$toLong":"$$NOW"},"$op_lease.deadline_at_ms"]}},
        { FIELD: { "$ne": marker(&ctx.lease,"reserved") }},
    ]};
    if state == "offered" {
        filter.insert(FIELD, doc! { "$ne": marker(&ctx.lease,"waiting") });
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
    Ok(result.matched_count == 1)
}
