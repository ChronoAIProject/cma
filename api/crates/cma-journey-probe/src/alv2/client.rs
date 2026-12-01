//! The finite observer's authenticated public reads and immutable receipt projection.
mod identity;
use super::{
    config::FiniteConfig,
    evidence::{decode, digest, Error, EvidenceBundle, Result},
    types::*,
};
pub use identity::{ServingObservation, VerifiedServingObservation};
use reqwest::{
    header::{HeaderValue, ACCEPT, AUTHORIZATION},
    Client,
};
use serde::{Deserialize, Serialize};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use url::Url;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BuildInfo {
    pub version: Id,
    pub source_sha: Commit,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptKind {
    SandboxCommand,
    AgentCreation,
    ResponseCommand,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiptState {
    Admitted,
    Applied,
    Rejected,
}

/// Independently captured original authenticated submission and its admitted receipt.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OriginalSubmission {
    pub locator: Id,
    pub operator_ref: Id,
    pub candidate_commit: Commit,
    pub lane: Lane,
    pub run_id: Id,
    pub fixture_id: Id,
    pub kind: ReceiptKind,
    pub operation_ref: Id,
    pub resource_ref: Option<Id>,
    pub request_sha256: Sha,
    pub admission_response_ref: Artifact,
    pub admission_http_status: u16,
    pub replica_ref: Id,
    pub process_ref: Id,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Receipt {
    pub operation_ref: Id,
    pub resource_ref: Option<Id>,
    pub state: ReceiptState,
    pub response_sha256: Sha,
    pub request_sha256: Sha,
    pub original_admission_sha256: Sha,
}

impl Receipt {
    pub fn parse(
        kind: ReceiptKind,
        expected_operation: &Id,
        expected_resource: Option<&Id>,
        request_sha256: &Sha,
        original: &OriginalSubmission,
        status: u16,
        bytes: &[u8],
    ) -> Result<Self> {
        if original.kind != kind
            || &original.operation_ref != expected_operation
            || original.resource_ref.as_ref() != expected_resource
            || &original.request_sha256 != request_sha256
            || !matches!(original.admission_http_status, 200 | 201 | 202)
        {
            return Err(Error::Invalid("original submission receipt identity"));
        }
        if !matches!(status, 200 | 201 | 202) {
            return Err(Error::Invalid("receipt HTTP status"));
        }
        let value: serde_json::Value = decode(bytes)?;
        let (operation, resource, state) = match kind {
            ReceiptKind::SandboxCommand => (
                value.get("command_id"),
                value.get("sandbox_id"),
                match value.pointer("/state/status").and_then(|v| v.as_str()) {
                    Some("queued") => ReceiptState::Admitted,
                    Some("applied") => ReceiptState::Applied,
                    Some("rejected") => ReceiptState::Rejected,
                    _ => return Err(Error::Invalid("sandbox command state")),
                },
            ),
            ReceiptKind::AgentCreation if status == 202 => {
                (value.get("id"), None, ReceiptState::Admitted)
            }
            ReceiptKind::AgentCreation => (
                value.get("id"),
                value.get("agent_id"),
                match value.get("status").and_then(|v| v.as_str()) {
                    Some(
                        "queued" | "running" | "ready" | "waiting_for_connection" | "provisioning",
                    ) => ReceiptState::Admitted,
                    Some("succeeded") => ReceiptState::Applied,
                    Some("failed" | "cancelled") => ReceiptState::Rejected,
                    _ => return Err(Error::Invalid("creation operation state")),
                },
            ),
            ReceiptKind::ResponseCommand => {
                let receipt = value.get("receipt").unwrap_or(&value);
                let state = if status == 202 {
                    ReceiptState::Admitted
                } else {
                    match value.get("status").and_then(|v| v.as_str()) {
                        Some("queued" | "in_progress" | "waiting_action") => ReceiptState::Admitted,
                        Some("completed") => ReceiptState::Applied,
                        Some("failed" | "cancelled") => ReceiptState::Rejected,
                        _ => return Err(Error::Invalid("response command state")),
                    }
                };
                (receipt.get("command_id"), receipt.get("agent_id"), state)
            }
        };
        let operation_ref = parse_id(operation)?.ok_or(Error::Invalid("receipt operation"))?;
        let resource_ref = parse_id(resource)?;
        if &operation_ref != expected_operation || resource_ref.as_ref() != expected_resource {
            return Err(Error::Invalid("receipt identity"));
        }
        Ok(Self {
            operation_ref,
            resource_ref,
            state,
            response_sha256: digest(bytes),
            request_sha256: original.request_sha256.clone(),
            original_admission_sha256: original.admission_response_ref.sha256.clone(),
        })
    }
}

fn parse_id(value: Option<&serde_json::Value>) -> Result<Option<Id>> {
    value
        .filter(|value| !value.is_null())
        .map(|value| {
            Id::new(
                value
                    .as_str()
                    .ok_or(Error::Invalid("receipt identity type"))?,
            )
            .map_err(|_| Error::Invalid("receipt identifier"))
        })
        .transpose()
}

pub struct LifecycleClient {
    config: Arc<FiniteConfig>,
    client: Client,
    imported: Option<EvidenceBundle>,
    preflight_verified: AtomicBool,
}

#[derive(Clone, Debug)]
pub struct PublicObservation {
    pub replica_ref: Id,
    pub process_ref: Id,
    pub candidate_commit: Commit,
    pub dispatch: Instant,
    pub api_return: Instant,
    pub status: u16,
    pub receipt_sha256: Sha,
    pub receipt: Receipt,
    pub serving: VerifiedServingObservation,
}

impl LifecycleClient {
    pub fn new(config: Arc<FiniteConfig>) -> Result<Self> {
        config.validate()?;
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_millis(config.request_timeout_ms.get()))
            .build()
            .map_err(|_| Error::Invalid("HTTPS client"))?;
        let imported = config
            .imported_bundle
            .as_ref()
            .map(|bundle| bundle.read(&config.manifest))
            .transpose()?;
        Ok(Self {
            config,
            client,
            imported,
            preflight_verified: AtomicBool::new(false),
        })
    }

    fn endpoint(&self, replica_ref: &Id) -> Result<&super::config::ReplicaEndpoint> {
        self.config
            .endpoints
            .iter()
            .find(|endpoint| &endpoint.replica_ref == replica_ref)
            .ok_or(Error::Invalid("unknown replica"))
    }

    fn authorization(&self, fixture_ref: &Id) -> Result<HeaderValue> {
        let credential = self
            .config
            .credentials
            .iter()
            .find(|credential| &credential.fixture_id == fixture_ref)
            .ok_or(Error::Invalid("unknown fixture"))?;
        let key = crate::config::secret(&credential.bearer_file)
            .map_err(|_| Error::Invalid("fixture credential"))?;
        let mut authorization = HeaderValue::from_str(&format!(
            "Bearer {}",
            key.to_str()
                .map_err(|_| Error::Invalid("credential encoding"))?
        ))
        .map_err(|_| Error::Invalid("credential encoding"))?;
        authorization.set_sensitive(true);
        Ok(authorization)
    }

    pub fn import_case(&self, context: &CaseContext<'_>) -> Result<OperationResult> {
        if &self.config.manifest != context.manifest {
            return Err(Error::Invalid("case candidate scope"));
        }
        let imported = self
            .config
            .imported_bundle
            .as_ref()
            .ok_or(Error::Invalid("authorized case input unavailable"))?;
        let bundle = self
            .imported
            .as_ref()
            .ok_or(Error::Invalid("authorized case input unavailable"))?;
        if &bundle.manifest_sha256 != context.evidence.manifest_sha256() {
            return Err(Error::Invalid("case manifest digest"));
        }
        let planned = bundle
            .manifest
            .cases
            .iter()
            .find(|case| case.case_id == context.case.case_id)
            .ok_or(Error::Invalid("case not planned"))?;
        if planned != context.case {
            return Err(Error::Invalid("case plan changed"));
        }
        let result = bundle
            .case_result(&context.case.case_id)
            .ok_or(Error::Invalid("case observation unavailable"))?;
        context
            .evidence
            .import_case_artifacts(&imported.directory, &result)?;
        Ok(result)
    }

    async fn observed_get(
        &self,
        endpoint: &super::config::ReplicaEndpoint,
        fixture_ref: &Id,
        request_path: &str,
    ) -> Result<(VerifiedServingObservation, Vec<u8>, Instant, Instant, bool)> {
        let binding = self.config.replica_identity(endpoint)?;
        let nonce = Id::new(uuid::Uuid::new_v4().to_string()).expect("UUID");
        let request = self
            .client
            .get(path(&endpoint.origin, request_path))
            .header(AUTHORIZATION, self.authorization(fixture_ref)?)
            .header(ACCEPT, "application/json")
            .header(identity::NONCE_HEADER, nonce.as_str());
        let dispatch = Instant::now();
        let response = request
            .send()
            .await
            .map_err(|_| Error::Invalid("public observation unavailable"))?;
        let status = response.status().as_u16();
        let json = crate::protocol::http::content_type(&response) == Some("application/json");
        let headers = response.headers().clone();
        let bytes = crate::protocol::http::body(response, crate::protocol::http::MAX_BODY)
            .await
            .map_err(|_| Error::Invalid("public observation body"))?;
        let api_return = Instant::now();
        let serving = identity::verify(
            &binding,
            &nonce,
            "GET",
            request_path,
            status,
            &bytes,
            &headers,
        )?;
        Ok((serving, bytes, dispatch, api_return, json))
    }

    pub async fn preflight(&self, fixture_ref: &Id) -> Result<Vec<BuildInfo>> {
        self.preflight_verified.store(false, Ordering::Release);
        let mut builds = Vec::new();
        for endpoint in &self.config.endpoints {
            let (serving, bytes, _, _, json) = self
                .observed_get(endpoint, fixture_ref, "/api/v1/build-info")
                .await?;
            if serving.http_status != 200 || !json {
                return Err(Error::Invalid("build info response"));
            }
            let build: BuildInfo = decode(&bytes)?;
            if build.source_sha != serving.candidate_commit {
                return Err(Error::Invalid("actual candidate build"));
            }
            let (ready, _, _, _, _) = self.observed_get(endpoint, fixture_ref, "/readyz").await?;
            if ready.http_status != 200 {
                return Err(Error::Invalid("replica readiness"));
            }
            builds.push(build);
        }
        self.preflight_verified.store(true, Ordering::Release);
        Ok(builds)
    }

    pub async fn read_receipt(
        &self,
        replica_ref: &Id,
        fixture_ref: &Id,
        kind: ReceiptKind,
        operation_ref: &Id,
        resource_ref: Option<&Id>,
        request_sha256: &Sha,
    ) -> Result<PublicObservation> {
        if !self.preflight_verified.load(Ordering::Acquire) {
            return Err(Error::Invalid("candidate preflight required"));
        }
        let endpoint = self.endpoint(replica_ref)?;
        let original = self
            .config
            .original_submission(fixture_ref, operation_ref)?;
        if original.kind != kind
            || original.resource_ref.as_ref() != resource_ref
            || &original.request_sha256 != request_sha256
        {
            return Err(Error::Invalid("original submission receipt identity"));
        }
        let original_bytes = crate::config::bounded_read(
            &super::evidence::artifact_path(
                &self.config.preflight_artifact_directory,
                &original.admission_response_ref,
            )?,
            crate::protocol::http::MAX_BODY,
        )?;
        if digest(&original_bytes) != original.admission_response_ref.sha256 {
            return Err(Error::Invalid("original admission digest"));
        }
        // Creation admissions may have no allocated Agent yet. Validate their
        // immutable operation receipt before following the approved target.
        let original_resource =
            if kind == ReceiptKind::AgentCreation && original.admission_http_status == 202 {
                None
            } else {
                resource_ref
            };
        let mut original_admission = original.clone();
        original_admission.resource_ref = original_resource.cloned();
        Receipt::parse(
            kind,
            operation_ref,
            original_resource,
            request_sha256,
            &original_admission,
            original.admission_http_status,
            &original_bytes,
        )?;
        let prefix = match kind {
            ReceiptKind::SandboxCommand => "/api/v1/sandbox-commands/",
            ReceiptKind::AgentCreation => "/api/v1/agent-lifecycle/",
            ReceiptKind::ResponseCommand => "/api/v2/commands/",
        };
        let (serving, bytes, dispatch, api_return, json) = self
            .observed_get(endpoint, fixture_ref, &format!("{prefix}{operation_ref}"))
            .await?;
        if !json {
            return Err(Error::Invalid("receipt content type"));
        }
        let receipt = Receipt::parse(
            kind,
            operation_ref,
            resource_ref,
            request_sha256,
            &original,
            serving.http_status,
            &bytes,
        )?;
        Ok(PublicObservation {
            replica_ref: serving.replica_ref.clone(),
            process_ref: serving.process_ref.clone(),
            candidate_commit: serving.candidate_commit.clone(),
            dispatch,
            api_return,
            status: serving.http_status,
            receipt_sha256: receipt.response_sha256.clone(),
            receipt,
            serving,
        })
    }
}

fn path(origin: &Url, path: &str) -> Url {
    let mut url = origin.clone();
    url.set_path(path);
    url
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alv2::evidence::tests::id;

    #[test]
    fn admission_and_terminal_are_distinct_observations() {
        let request = digest(b"synthetic request");
        let queued =
            br#"{"command_id":"operation","sandbox_id":"resource","state":{"status":"queued"}}"#;
        let applied =
            br#"{"command_id":"operation","sandbox_id":"resource","state":{"status":"applied"}}"#;
        let operation = id("operation");
        let resource = id("resource");
        let original = OriginalSubmission {
            locator: id("original"),
            operator_ref: id("operator"),
            candidate_commit: Commit::new("a".repeat(40)).unwrap(),
            lane: Lane::LocalCmaV2,
            run_id: id("run"),
            fixture_id: id("fixture"),
            kind: ReceiptKind::SandboxCommand,
            operation_ref: operation.clone(),
            resource_ref: Some(resource.clone()),
            request_sha256: request.clone(),
            admission_response_ref: Artifact {
                path: "admission.json".into(),
                sha256: digest(queued),
                locator: None,
            },
            admission_http_status: 202,
            replica_ref: id("replica"),
            process_ref: id("process"),
        };
        let admitted = Receipt::parse(
            ReceiptKind::SandboxCommand,
            &operation,
            Some(&resource),
            &request,
            &original,
            202,
            queued,
        )
        .unwrap();
        let committed = Receipt::parse(
            ReceiptKind::SandboxCommand,
            &operation,
            Some(&resource),
            &request,
            &original,
            200,
            applied,
        )
        .unwrap();
        assert_eq!(admitted.state, ReceiptState::Admitted);
        assert_eq!(committed.state, ReceiptState::Applied);
        assert_eq!(admitted.operation_ref, committed.operation_ref);
        assert_eq!(admitted.request_sha256, committed.request_sha256);
        assert_ne!(admitted.response_sha256, committed.response_sha256);
        assert!(Receipt::parse(
            ReceiptKind::SandboxCommand,
            &operation,
            Some(&id("another")),
            &request,
            &original,
            200,
            applied
        )
        .is_err());
        assert!(Receipt::parse(
            ReceiptKind::SandboxCommand,
            &operation,
            Some(&resource),
            &digest(b"another request"),
            &original,
            200,
            applied
        )
        .is_err());
        assert_eq!(committed.original_admission_sha256, digest(queued));
    }
}
