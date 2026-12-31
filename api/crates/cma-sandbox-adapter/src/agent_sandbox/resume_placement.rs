//! Native retained placement records and Kubernetes observations.
use super::resume_affinity::{self, PAUSE_NODE, PLACEMENT};
use super::resume_placement_policy::{
    attachment_matches, pause_is_fresh, placement_advances, placement_attachment_uid,
    placement_bound, placement_home_matches, placement_identity, placement_native_record,
    placement_node_name, placement_pod_live, placement_record_fits, placement_request_matches,
};
use cma_runtime_wire::agent_sandbox::model::dns_label;
use k8s_openapi::api::{
    core::v1::{PersistentVolume, PersistentVolumeClaim, Pod},
    storage::v1::VolumeAttachment,
};
use kube::{api::DynamicObject, Api, Client, ResourceExt};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const READ_TIMEOUT: Duration = Duration::from_millis(500);
pub const RUNTIME_REQUEST_ANNOTATION: &str = "cma/native-runtime-request-sha256";
const RUNTIME_GENERATION: &str = "cma/runtime-generation";
const SUCCESSOR_AUTHORITY: &str = "native resume placement differs from successor authority";

#[derive(Clone)]
pub struct AttachmentReader {
    volumes: Api<PersistentVolume>,
    attachments: Api<VolumeAttachment>,
}

impl AttachmentReader {
    // formal: no decision — Construct the original cluster-scoped resource readers.
    pub fn new(client: Client) -> Self {
        Self {
            volumes: Api::all(client.clone()),
            attachments: Api::all(client),
        }
    }

    // formal: blocked — Read the exact PVC then named PV then named attachment, preserving absence and the original provider error. | kube Api and CSI attachment name | Stop before the next read on missing, changed or deleting custody. | resume_placement::native_resume_attachment_qualifies_each_link
    pub async fn attached_uid(
        &self,
        claims: &Api<PersistentVolumeClaim>,
        claim_name: &str,
        pvc_uid: &str,
        namespace: &str,
        prior: &PauseNode,
    ) -> Result<Option<String>, kube::Error> {
        let Some(claim) = claims.get_opt(claim_name).await? else {
            return Ok(None);
        };
        if !placement_identity(claim.metadata.uid.as_deref(), pvc_uid)
            || !placement_bound(
                claim.metadata.deletion_timestamp.is_some(),
                claim
                    .status
                    .as_ref()
                    .and_then(|status| status.phase.as_deref()),
            )
        {
            return Ok(None);
        }
        let Some(pv_name) = claim.spec.and_then(|spec| spec.volume_name) else {
            return Ok(None);
        };
        let Some(pv) = self.volumes.get_opt(&pv_name).await? else {
            return Ok(None);
        };
        if !placement_bound(
            pv.metadata.deletion_timestamp.is_some(),
            pv.status
                .as_ref()
                .and_then(|status| status.phase.as_deref()),
        ) {
            return Ok(None);
        }
        let Some(spec) = pv.spec else { return Ok(None) };
        if !spec.claim_ref.is_some_and(|reference| {
            placement_identity(reference.uid.as_deref(), pvc_uid)
                && placement_identity(reference.name.as_deref(), claim_name)
                && placement_identity(reference.namespace.as_deref(), namespace)
        }) {
            return Ok(None);
        }
        let Some(csi) = spec.csi else { return Ok(None) };
        let name = attachment_name(&csi.volume_handle, &csi.driver, &prior.node);
        let Some(attachment) = self.attachments.get_opt(&name).await? else {
            return Ok(None);
        };
        if !attachment_matches(
            attachment.metadata.deletion_timestamp.is_some(),
            (
                &attachment.spec.node_name,
                &attachment.spec.attacher,
                attachment.spec.source.persistent_volume_name.as_deref(),
            ),
            (&prior.node, &csi.driver, &pv_name),
            attachment
                .status
                .as_ref()
                .map(|status| (status.attached, status.detach_error.is_some())),
        ) {
            return Ok(None);
        }
        Ok(attachment.uid().filter(|uid| identifier(uid)))
    }
}

// formal: blocked — Preserve the Kubernetes CSI external-attacher name for the three ordered inputs. | SHA-256 | Preserve handle, driver and node byte order without an inserted separator. | resume_placement::native_resume_attachment_qualifies_each_link
pub fn attachment_name(handle: &str, driver: &str, node: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(handle);
    hash.update(driver);
    hash.update(node);
    format!("csi-{:x}", hash.finalize())
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RequestIdentity {
    generation: u64,
    sha256: String,
}

impl RequestIdentity {
    // formal: no decision — Retain the exact provider request generation and digest.
    pub fn new(generation: u64, sha256: String) -> Self {
        Self { generation, sha256 }
    }

    // formal: blocked — Read the member's positive generation then its request annotation. | Kubernetes ResourceExt and integer parsing | Preserve the distinct missing generation and missing digest refusals. | resume_placement::native_resume_records_preserve_shape_and_authority
    pub fn from_member(member: &DynamicObject) -> Result<Self, &'static str> {
        let generation = member
            .annotations()
            .get(RUNTIME_GENERATION)
            .and_then(|value| value.parse().ok())
            .filter(|generation| placement_advances(0, *generation))
            .ok_or("native resume successor generation is absent")?;
        let sha256 = member
            .annotations()
            .get(RUNTIME_REQUEST_ANNOTATION)
            .ok_or("native resume successor request is absent")?
            .clone();
        Ok(Self { generation, sha256 })
    }

    // formal: blocked — Pass both original member annotations through their existing integer and identity projection. | Kubernetes ResourceExt and integer parsing | Match generation and digest with the retained request. | resume_placement::native_resume_records_preserve_shape_and_authority
    pub fn matches_member(&self, member: &DynamicObject) -> bool {
        placement_request_matches(
            (
                member
                    .annotations()
                    .get(RUNTIME_GENERATION)
                    .and_then(|value| value.parse().ok()),
                member
                    .annotations()
                    .get(RUNTIME_REQUEST_ANNOTATION)
                    .map(String::as_str),
            ),
            (self.generation, &self.sha256),
        )
    }

    // formal: core — Compare both fields of the exact typed request identity. | agent_sandbox::resume_placement_policy::placement_request_matches
    fn matches(&self, request: &Self) -> bool {
        placement_request_matches(
            (Some(request.generation), Some(&request.sha256)),
            (self.generation, &self.sha256),
        )
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PauseNode {
    sandbox_uid: String,
    pvc_uid: String,
    predecessor: RequestIdentity,
    node: String,
    observed_at_ms: u64,
}

impl PauseNode {
    // formal: no decision — Retain the original observed node and authority, with the sampled time.
    pub fn new(
        sandbox_uid: String,
        pvc_uid: String,
        predecessor: RequestIdentity,
        node: String,
        observed_at_ms: u64,
    ) -> Self {
        Self {
            sandbox_uid,
            pvc_uid,
            predecessor,
            node,
            observed_at_ms,
        }
    }

    // formal: blocked — Decode the prior hint and apply exact Home, member and first freshness check. | Serde, Kubernetes ResourceExt and SystemTime | A malformed or mismatched hint cannot cause an attachment read. | resume_placement::native_resume_records_preserve_shape_and_authority
    pub fn candidate(member: &DynamicObject, sandbox_uid: &str, pvc_uid: &str) -> Option<Self> {
        let prior: Self = decode(member, PAUSE_NODE).ok()??;
        (prior.matches_origin(sandbox_uid, pvc_uid)
            && prior.predecessor.matches_member(member)
            && prior.fresh())
        .then_some(prior)
    }

    // formal: blocked — Validate the exact Home UIDs and the retained Kubernetes node name. | original Wire DNS label grammar | Split on each original dot and refuse empty or malformed labels. | resume_placement::native_resume_records_preserve_shape_and_authority
    fn matches_origin(&self, sandbox_uid: &str, pvc_uid: &str) -> bool {
        placement_home_matches((&self.sandbox_uid, &self.pvc_uid), (sandbox_uid, pvc_uid))
            && valid_node(&self.node)
    }

    // formal: blocked — Sample the actual time for this check. | SystemTime | The checked rule refuses a backwards clock and admits at most sixty seconds. | resume_placement::native_resume_records_preserve_shape_and_authority
    pub fn fresh(&self) -> bool {
        pause_is_fresh(unix_millis(), self.observed_at_ms)
    }

    // formal: blocked — Set the existing pause annotation using the exact retained record. | Serde and Kubernetes patch JSON | Serialization failure retains the original refusal. | resume_placement::native_resume_records_preserve_shape_and_authority
    pub fn write_annotation(&self, patch: &mut Value) -> Result<(), &'static str> {
        patch["metadata"]["annotations"][PAUSE_NODE] = json!(encode(self)?);
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    prior: PauseNode,
    successor: RequestIdentity,
    attachment_uid: String,
}

impl Placement {
    // formal: no decision — Retain the exact observed attachment and successor with the original hint.
    pub fn new(prior: PauseNode, successor: RequestIdentity, attachment_uid: String) -> Self {
        Self {
            prior,
            successor,
            attachment_uid,
        }
    }

    // formal: no decision — Return the original retained node.
    pub fn into_node(self) -> String {
        self.prior.node
    }

    // formal: core — Project the original prior node into the existing affinity term. | agent_sandbox::resume_affinity::prior_node_term
    fn term(&self) -> Value {
        resume_affinity::prior_node_term(&self.prior.node)
    }

    // formal: core — Decode the original retained placement without changing its Serde shape. | agent_sandbox::resume_placement::decode
    pub fn from_annotation(member: &DynamicObject) -> Result<Option<Self>, &'static str> {
        decode(member, PLACEMENT)
    }

    // formal: blocked — Validate decoded placement against original native Home, member, successor and attachment authority. | Kubernetes ResourceExt and Serde | Every authority must match and successive generations must increase. | resume_placement::native_resume_records_preserve_shape_and_authority
    pub fn from_member(
        member: &DynamicObject,
        native_vct: bool,
        sandbox_uid: &str,
        pvc_uid: &str,
    ) -> Result<Option<Self>, &'static str> {
        let Some(placement) = placement_native_record(Self::from_annotation(member)?, native_vct)
            .map_err(|()| SUCCESSOR_AUTHORITY)?
        else {
            return Ok(None);
        };
        if !placement.prior.matches_origin(sandbox_uid, pvc_uid)
            || !placement_identity(member.metadata.uid.as_deref(), sandbox_uid)
            || !placement.successor.matches_member(member)
            || !identifier(&placement.attachment_uid)
            || !placement_advances(
                placement.prior.predecessor.generation,
                placement.successor.generation,
            )
        {
            return Err(SUCCESSOR_AUTHORITY);
        }
        Ok(Some(placement))
    }

    // formal: core — Accept only the original typed successor identity. | agent_sandbox::resume_placement_policy::placement_request_matches
    pub fn matches_request(&self, request: &RequestIdentity) -> bool {
        self.successor.matches(request)
    }

    // formal: core — Accept only the predecessor of this retained placement. | agent_sandbox::resume_placement_policy::placement_request_matches
    pub fn matches_predecessor(&self, request: &RequestIdentity) -> bool {
        self.prior.predecessor.matches(request)
    }

    // formal: blocked — Preserve the previous placement decode before checking the live affinity. | Serde and Kubernetes preference equality | Pass the actual terms to the existing affinity admission. | resume_placement::native_resume_records_preserve_shape_and_authority
    pub fn can_admit<E>(
        &self,
        actual: &DynamicObject,
        rejected: impl Fn(&str) -> E,
    ) -> Result<bool, E> {
        let term = self.term();
        let previous = Self::from_annotation(actual)
            .map_err(&rejected)?
            .map(|placement| placement.term());
        resume_affinity::can_admit(actual, &term, previous, rejected)
    }

    // formal: blocked — Append the preference, record the original placement, then hash the spec excluding the two shutdown fields. | Kubernetes and Serde Value, Layer 3 provider digest | Preserve mutation order and propagate the original error before publishing the spec digest. | resume_placement::native_resume_records_preserve_shape_and_authority
    pub fn apply<E>(
        &self,
        desired: &mut DynamicObject,
        spec_annotation: &str,
        digest: impl FnOnce(&Value) -> Result<String, E>,
        rejected: impl Fn(&str) -> E,
    ) -> Result<(), E> {
        resume_affinity::append_term(desired, self.term(), &rejected)?;
        desired
            .annotations_mut()
            .insert(PLACEMENT.into(), encode(self).map_err(&rejected)?);
        let mut spec = desired.data["spec"].clone();
        if let Some(fields) = spec.as_object_mut() {
            fields.remove("shutdownTime");
            fields.remove("shutdownPolicy");
        }
        let digest = digest(&spec)?;
        desired
            .annotations_mut()
            .insert(spec_annotation.into(), digest);
        Ok(())
    }
}

// formal: blocked — Sample a wall clock and preserve the fallible Unix-millisecond conversion. | SystemTime | Pre-epoch and unrepresentable times produce None. | resume_placement::native_resume_records_preserve_shape_and_authority
pub fn unix_millis() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

// formal: blocked — Qualify the original UID length and control-character exclusion. | Rust Unicode char classification | Reject empty, overlong and control-containing observations. | resume_placement::native_resume_attachment_qualifies_each_link
fn identifier(value: &str) -> bool {
    placement_attachment_uid(value.len(), value.chars().any(char::is_control))
}

// formal: blocked — Apply the existing bounded Kubernetes node grammar to every dot-delimited label. | Rust string split and verified Wire DNS label | Empty, oversized or invalid node labels cannot become a scheduling preference. | resume_placement::native_resume_records_preserve_shape_and_authority
pub fn valid_node(node: &str) -> bool {
    placement_node_name(node.len(), node.split('.').all(dns_label))
}

// formal: blocked — Serialize the original record with the existing typed refusal. | Serde | Keep the annotation string and refusal text. | resume_placement::native_resume_records_preserve_shape_and_authority
pub fn encode<T: Serialize>(record: &T) -> Result<String, &'static str> {
    serde_json::to_string(record).map_err(|_| "invalid native resume placement record")
}

// formal: blocked — Reject out-of-bound records before using the original Serde decoder. | Kubernetes ResourceExt and Serde | Distinguish absent, oversized and malformed records. | resume_placement::native_resume_records_preserve_shape_and_authority
pub fn decode<T: DeserializeOwned>(
    member: &DynamicObject,
    name: &str,
) -> Result<Option<T>, &'static str> {
    member
        .annotations()
        .get(name)
        .map(|record| {
            if !placement_record_fits(record.len()) {
                return Err("native resume placement record exceeds its bound");
            }
            serde_json::from_str(record).map_err(|_| "invalid native resume placement record")
        })
        .transpose()
}

// formal: blocked — Remove the old pause hint only when the live member carries it. | Kubernetes ResourceExt and Serde patch JSON | Preserve omission versus an explicit null. | resume_placement::native_resume_records_preserve_shape_and_authority
pub fn clear_pause_annotation(member: &DynamicObject, patch: &mut Value) {
    if member.annotations().contains_key(PAUSE_NODE) {
        patch["metadata"]["annotations"][PAUSE_NODE] = Value::Null;
    }
}

// formal: blocked — Read the original predecessor Pod under the existing timeout. | kube Api and Tokio timeout | A missing Pod, read error or expired observation supplies no hint. | resume_placement::native_resume_attachment_qualifies_each_link
pub async fn observe_pause_pod(pods: &Api<Pod>, name: &str) -> Option<Pod> {
    match tokio::time::timeout(READ_TIMEOUT, pods.get_opt(name)).await {
        Ok(Ok(pod)) => pod,
        _ => {
            tracing::debug!("native resume placement could not observe the predecessor Pod");
            None
        }
    }
}

// formal: blocked — Retain only the original live, owned Pod's node after checking its actual PVC volumes. | Kubernetes Pod and Wire DNS label | Refuse missing spec, invalid node or a Pod that did not mount the retained claim. | resume_placement::native_resume_records_preserve_shape_and_authority
pub fn pause_pod_node<'a>(pod: &'a Pod, owned: bool, claim: &str) -> Option<&'a str> {
    if !placement_pod_live(
        owned,
        pod.metadata.deletion_timestamp.is_some(),
        pod.metadata.uid.as_deref(),
    ) {
        return None;
    }
    let spec = pod.spec.as_ref()?;
    let node = spec.node_name.as_deref().filter(|node| valid_node(node))?;
    spec.volumes
        .as_ref()
        .is_some_and(|volumes| {
            volumes.iter().any(|volume| {
                volume
                    .persistent_volume_claim
                    .as_ref()
                    .is_some_and(|volume| placement_identity(Some(&volume.claim_name), claim))
            })
        })
        .then_some(node)
}
