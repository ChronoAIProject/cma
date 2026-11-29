//! A scheduling preference may reuse an attachment on the stopped Pod's node.
use super::{model, pods, rejected, AgentSandboxClient, NativePoolHomeOrigin, Result};
use crate::{provider::ProviderSandboxRequest, provider_request_digest};
use k8s_openapi::api::{core::v1::PersistentVolume, storage::v1::VolumeAttachment};
use kube::{
    api::{DynamicObject, ListParams},
    Api, Client, ResourceExt,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const PAUSE_NODE: &str = "cma/native-resume-pause-node";
const PLACEMENT: &str = "cma/native-resume-placement";
const PREFERRED: &str = "preferredDuringSchedulingIgnoredDuringExecution";
const PREFERRED_PATH: &str =
    "/spec/podTemplate/spec/affinity/nodeAffinity/preferredDuringSchedulingIgnoredDuringExecution";
const MAX_AGE: Duration = Duration::from_secs(60);
const READ_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub(super) struct AttachmentReader {
    volumes: Api<PersistentVolume>,
    attachments: Api<VolumeAttachment>,
}

impl AttachmentReader {
    pub(super) fn new(client: Client) -> Self {
        Self {
            volumes: Api::all(client.clone()),
            attachments: Api::all(client),
        }
    }

    async fn attached_uid(
        &self,
        client: &AgentSandboxClient,
        origin: &NativePoolHomeOrigin,
        prior: &PauseNode,
    ) -> Result<Option<String>> {
        let claim_name = origin.storage_reference()?;
        let Some(claim) = client
            .claims
            .get_opt(&claim_name)
            .await
            .map_err(super::api_error)?
        else {
            return Ok(None);
        };
        if claim.uid().as_deref() != Some(&origin.pvc_uid)
            || claim.metadata.deletion_timestamp.is_some()
            || claim
                .status
                .is_none_or(|status| status.phase.as_deref() != Some("Bound"))
        {
            return Ok(None);
        }
        let Some(pv_name) = claim.spec.and_then(|spec| spec.volume_name) else {
            return Ok(None);
        };
        let Some(pv) = self
            .volumes
            .get_opt(&pv_name)
            .await
            .map_err(super::api_error)?
        else {
            return Ok(None);
        };
        if pv.metadata.deletion_timestamp.is_some()
            || pv
                .status
                .is_none_or(|status| status.phase.as_deref() != Some("Bound"))
        {
            return Ok(None);
        }
        let Some(spec) = pv.spec else { return Ok(None) };
        if !spec.claim_ref.is_some_and(|reference| {
            reference.uid.as_deref() == Some(&origin.pvc_uid)
                && reference.name.as_deref() == Some(&claim_name)
                && reference.namespace.as_deref() == Some(&client.config.namespace)
        }) {
            return Ok(None);
        }
        let Some(csi) = spec.csi else { return Ok(None) };
        let name = attachment_name(&csi.volume_handle, &csi.driver, &prior.node);
        let Some(attachment) = self
            .attachments
            .get_opt(&name)
            .await
            .map_err(super::api_error)?
        else {
            return Ok(None);
        };
        if attachment.metadata.deletion_timestamp.is_some()
            || attachment.spec.node_name != prior.node
            || attachment.spec.attacher != csi.driver
            || attachment.spec.source.persistent_volume_name.as_deref() != Some(&pv_name)
            || !attachment
                .status
                .as_ref()
                .is_some_and(|status| status.attached && status.detach_error.is_none())
        {
            return Ok(None);
        }
        Ok(attachment.uid().filter(|uid| identifier(uid)))
    }
}

pub(super) fn attachment_name(handle: &str, driver: &str, node: &str) -> String {
    // The CSI external-attacher uses this key to identify one volume/node pair.
    let mut hash = Sha256::new();
    hash.update(handle);
    hash.update(driver);
    hash.update(node);
    format!("csi-{:x}", hash.finalize())
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RequestIdentity {
    generation: u64,
    sha256: String,
}

impl RequestIdentity {
    fn new(request: &ProviderSandboxRequest) -> Result<Self> {
        Ok(Self {
            generation: crate::hosted::provider_request_identity(request)?.generation,
            sha256: provider_request_digest(request)?,
        })
    }

    fn matches_member(&self, member: &DynamicObject) -> bool {
        member
            .annotations()
            .get("cma/runtime-generation")
            .and_then(|v| v.parse().ok())
            == Some(self.generation)
            && member
                .annotations()
                .get(super::pool::RUNTIME_REQUEST_ANNOTATION)
                == Some(&self.sha256)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PauseNode {
    sandbox_uid: String,
    pvc_uid: String,
    predecessor: RequestIdentity,
    node: String,
    observed_at_ms: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Placement {
    prior: PauseNode,
    successor: RequestIdentity,
    attachment_uid: String,
}

impl Placement {
    pub(super) fn from_member(
        member: &DynamicObject,
        origin: &NativePoolHomeOrigin,
    ) -> Result<Option<Self>> {
        let Some(placement) = decode::<Self>(member, PLACEMENT)? else {
            return Ok(None);
        };
        if !origin.claim.request.home.policy.is_native_vct()
            || !placement.prior.matches_origin(origin)
            || member.uid().as_deref() != Some(&origin.sandbox_uid)
            || !placement.successor.matches_member(member)
            || !identifier(&placement.attachment_uid)
            || placement.prior.predecessor.generation >= placement.successor.generation
        {
            return Err(rejected(
                "native resume placement differs from successor authority",
            ));
        }
        Ok(Some(placement))
    }

    pub(super) fn for_request(self, request: &ProviderSandboxRequest) -> Result<Option<Self>> {
        Ok((self.successor == RequestIdentity::new(request)?).then_some(self))
    }

    pub(super) fn apply(&self, desired: &mut DynamicObject) -> Result<()> {
        let terms =
            &mut desired.data["spec"]["podTemplate"]["spec"]["affinity"]["nodeAffinity"][PREFERRED];
        if terms.is_null() {
            *terms = json!([]);
        }
        terms.as_array_mut().ok_or_else(|| rejected("invalid native preferred node affinity"))?.push(json!({
            "weight": 100, "preference": {"matchFields": [{"key": "metadata.name", "operator": "In", "values": [&self.prior.node]}]}
        }));
        desired
            .annotations_mut()
            .insert(PLACEMENT.into(), encode(self)?);
        let mut spec = desired.data["spec"].clone();
        if let Some(fields) = spec.as_object_mut() {
            fields.remove("shutdownTime");
            fields.remove("shutdownPolicy");
        }
        let digest = provider_request_digest(&spec)?;
        desired
            .annotations_mut()
            .insert(super::SPEC_ANNOTATION.into(), digest);
        Ok(())
    }
}

impl PauseNode {
    fn matches_origin(&self, origin: &NativePoolHomeOrigin) -> bool {
        self.sandbox_uid == origin.sandbox_uid
            && self.pvc_uid == origin.pvc_uid
            && valid_node(&self.node)
    }

    fn fresh(&self) -> bool {
        unix_millis()
            .and_then(|now| now.checked_sub(self.observed_at_ms))
            .is_some_and(|age| Duration::from_millis(age) <= MAX_AGE)
    }
}

fn unix_millis() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

fn identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 253 && !value.chars().any(char::is_control)
}

fn valid_node(node: &str) -> bool {
    node.len() <= 253 && node.split('.').all(model::dns_label)
}

fn encode<T: Serialize>(record: &T) -> Result<String> {
    serde_json::to_string(record).map_err(|_| rejected("invalid native resume placement record"))
}

fn decode<T: DeserializeOwned>(member: &DynamicObject, name: &str) -> Result<Option<T>> {
    member
        .annotations()
        .get(name)
        .map(|record| {
            if record.len() > 2048 {
                return Err(rejected("native resume placement record exceeds its bound"));
            }
            serde_json::from_str(record)
                .map_err(|_| rejected("invalid native resume placement record"))
        })
        .transpose()
}

impl AgentSandboxClient {
    pub(super) async fn capture_pause_node(
        &self,
        member: &DynamicObject,
        request: &ProviderSandboxRequest,
        patch: &mut Value,
    ) -> Result<()> {
        if member.annotations().contains_key(PAUSE_NODE) {
            patch["metadata"]["annotations"][PAUSE_NODE] = Value::Null;
        }
        if self.resume_attachments.is_none() {
            return Ok(());
        }
        let Some(origin) = member.annotations().get(super::NATIVE_HOME_ANNOTATION) else {
            return Ok(());
        };
        let origin: NativePoolHomeOrigin =
            serde_json::from_str(origin).map_err(|_| rejected("invalid native home origin"))?;
        if !origin.claim.request.home.policy.is_native_vct() {
            return Ok(());
        }
        let name = member.name_any();
        let params = ListParams::default()
            .labels(&pods::selector(&name))
            .limit(3);
        let page = match tokio::time::timeout(READ_TIMEOUT, self.pods.list(&params)).await {
            Ok(Ok(page)) => page,
            _ => {
                tracing::debug!("native resume placement could not observe the predecessor Pod");
                return Ok(());
            }
        };
        if page
            .metadata
            .continue_
            .is_some_and(|value| !value.is_empty())
        {
            return Ok(());
        }
        let claim = origin.storage_reference()?;
        let mut owned = page
            .items
            .iter()
            .filter(|pod| model::owned_pod(pod, &self.config, &name, &origin.sandbox_uid));
        let Some(pod) = owned.next() else {
            return Ok(());
        };
        if owned.next().is_some()
            || pod.metadata.deletion_timestamp.is_some()
            || pod.uid().is_none()
        {
            return Ok(());
        }
        let Some(spec) = pod.spec.as_ref() else {
            return Ok(());
        };
        let Some(node) = spec.node_name.as_ref().filter(|node| valid_node(node)) else {
            return Ok(());
        };
        if !spec.volumes.as_ref().is_some_and(|volumes| {
            volumes.iter().any(|volume| {
                volume
                    .persistent_volume_claim
                    .as_ref()
                    .is_some_and(|volume| volume.claim_name == claim)
            })
        }) {
            return Ok(());
        }
        if let Some(observed_at_ms) = unix_millis() {
            let prior = PauseNode {
                sandbox_uid: origin.sandbox_uid,
                pvc_uid: origin.pvc_uid,
                predecessor: RequestIdentity::new(request)?,
                node: node.clone(),
                observed_at_ms,
            };
            patch["metadata"]["annotations"][PAUSE_NODE] = json!(encode(&prior)?);
        }
        Ok(())
    }

    pub(super) async fn admit_resume_placement(
        &self,
        member: &DynamicObject,
        origin: &NativePoolHomeOrigin,
        next: &ProviderSandboxRequest,
        desired: &mut DynamicObject,
    ) -> Result<()> {
        let Some(reader) = self.resume_attachments.as_ref() else {
            return Ok(());
        };
        let prior = match decode::<PauseNode>(member, PAUSE_NODE) {
            Ok(Some(prior))
                if prior.matches_origin(origin)
                    && prior.predecessor.matches_member(member)
                    && prior.fresh() =>
            {
                prior
            }
            _ => return Ok(()),
        };
        match tokio::time::timeout(READ_TIMEOUT, reader.attached_uid(self, origin, &prior)).await {
            Ok(Ok(Some(attachment_uid))) if prior.fresh() => {
                let placement = Placement {
                    prior,
                    successor: RequestIdentity::new(next)?,
                    attachment_uid,
                };
                placement.apply(desired)?;
                tracing::debug!("native retained resume admitted a prior-node preference");
            }
            Ok(Ok(_)) => (),
            _ => {
                tracing::debug!("native resume placement could not observe the retained attachment")
            }
        }
        Ok(())
    }
}

pub(super) fn verify_predecessor(
    member: &DynamicObject,
    previous: &ProviderSandboxRequest,
) -> Result<()> {
    if let Some(placement) = decode::<Placement>(member, PLACEMENT)? {
        if placement.prior.predecessor != RequestIdentity::new(previous)? {
            return Err(rejected(
                "native resume placement differs from predecessor authority",
            ));
        }
    }
    Ok(())
}

pub(super) fn matches(actual: &DynamicObject, desired: &DynamicObject) -> bool {
    if !desired
        .annotations()
        .contains_key(super::NATIVE_HOME_ANNOTATION)
    {
        return true;
    }
    let actual_terms = actual.data.pointer(PREFERRED_PATH);
    let desired_terms = desired.data.pointer(PREFERRED_PATH);
    actual.annotations().get(PLACEMENT) == desired.annotations().get(PLACEMENT)
        && (actual_terms == desired_terms
            || (empty_terms(actual_terms) && empty_terms(desired_terms)))
}

fn empty_terms(terms: Option<&Value>) -> bool {
    terms.is_none_or(|terms| terms.as_array().is_some_and(Vec::is_empty))
}

pub(super) fn generation_patch(
    actual: &DynamicObject,
    desired: &DynamicObject,
    version: &str,
) -> Value {
    let mut patch = json!({
        "metadata": {"uid": actual.uid(), "resourceVersion": version, "annotations": desired.annotations()},
        "spec": desired.data["spec"],
    });
    if actual.annotations().contains_key(PAUSE_NODE) {
        patch["metadata"]["annotations"][PAUSE_NODE] = Value::Null;
    }
    if actual.annotations().contains_key(PLACEMENT)
        && !desired.annotations().contains_key(PLACEMENT)
    {
        patch["metadata"]["annotations"][PLACEMENT] = Value::Null;
        if desired.data.pointer(PREFERRED_PATH).is_none() {
            patch["spec"]["podTemplate"]["spec"]["affinity"]["nodeAffinity"][PREFERRED] =
                Value::Null;
        }
    }
    patch
}
