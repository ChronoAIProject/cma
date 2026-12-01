//! The finite observer's authenticated public reads and immutable receipt projection.
use super::{
    config::FiniteConfig,
    evidence::{decode, digest, Error, EvidenceBundle, Result},
    types::*,
};
use reqwest::{
    header::{HeaderValue, ACCEPT, AUTHORIZATION},
    Client,
};
use serde::Deserialize;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use url::Url;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BuildInfo {
    pub version: Id,
    pub source_sha: Commit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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

#[derive(Clone, Debug, PartialEq)]
pub struct Receipt {
    pub operation_ref: Id,
    pub resource_ref: Option<Id>,
    pub state: ReceiptState,
    pub response_sha256: Sha,
    pub request_sha256: Sha,
}

impl Receipt {
    pub fn parse(
        kind: ReceiptKind,
        expected_operation: &Id,
        expected_resource: Option<&Id>,
        request_sha256: &Sha,
        status: u16,
        bytes: &[u8],
    ) -> Result<Self> {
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
            request_sha256: request_sha256.clone(),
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

    pub async fn preflight(&self, fixture_ref: &Id) -> Result<Vec<BuildInfo>> {
        let mut builds = Vec::new();
        for endpoint in &self.config.endpoints {
            let authorization = self.authorization(fixture_ref)?;
            let response = self
                .client
                .get(path(&endpoint.origin, "/api/v1/build-info"))
                .header(AUTHORIZATION, authorization.clone())
                .header(ACCEPT, "application/json")
                .send()
                .await
                .map_err(|_| Error::Invalid("build info unavailable"))?;
            if !response.status().is_success()
                || crate::protocol::http::content_type(&response) != Some("application/json")
            {
                return Err(Error::Invalid("build info response"));
            }
            let bytes = crate::protocol::http::body(response, crate::protocol::http::MAX_BODY)
                .await
                .map_err(|_| Error::Invalid("build info body"))?;
            let build: BuildInfo = decode(&bytes)?;
            if build.source_sha != self.config.manifest.candidate_commit {
                return Err(Error::Invalid("actual candidate build"));
            }
            let ready = self
                .client
                .get(path(&endpoint.origin, "/readyz"))
                .header(AUTHORIZATION, authorization)
                .send()
                .await
                .map_err(|_| Error::Invalid("readyz unavailable"))?;
            if ready.status().as_u16() != 200 {
                return Err(Error::Invalid("replica readiness"));
            }
            crate::protocol::http::body(ready, crate::protocol::http::MAX_BODY)
                .await
                .map_err(|_| Error::Invalid("readyz body"))?;
            builds.push(build);
        }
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
        let endpoint = self.endpoint(replica_ref)?;
        let prefix = match kind {
            ReceiptKind::SandboxCommand => "/api/v1/sandbox-commands/",
            ReceiptKind::AgentCreation => "/api/v1/agent-lifecycle/",
            ReceiptKind::ResponseCommand => "/api/v2/commands/",
        };
        let url = path(&endpoint.origin, &format!("{prefix}{operation_ref}"));
        let request = self
            .client
            .get(url)
            .header(AUTHORIZATION, self.authorization(fixture_ref)?)
            .header(ACCEPT, "application/json");
        let dispatch = Instant::now();
        let response = request
            .send()
            .await
            .map_err(|_| Error::Invalid("public receipt unavailable"))?;
        let status = response.status().as_u16();
        if crate::protocol::http::content_type(&response) != Some("application/json") {
            return Err(Error::Invalid("receipt content type"));
        }
        let bytes = crate::protocol::http::body(response, crate::protocol::http::MAX_BODY)
            .await
            .map_err(|_| Error::Invalid("receipt body"))?;
        let api_return = Instant::now();
        let receipt = Receipt::parse(
            kind,
            operation_ref,
            resource_ref,
            request_sha256,
            status,
            &bytes,
        )?;
        Ok(PublicObservation {
            replica_ref: replica_ref.clone(),
            process_ref: endpoint.process_ref.clone(),
            candidate_commit: self.config.manifest.candidate_commit.clone(),
            dispatch,
            api_return,
            status,
            receipt_sha256: receipt.response_sha256.clone(),
            receipt,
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
        let admitted = Receipt::parse(
            ReceiptKind::SandboxCommand,
            &operation,
            Some(&resource),
            &request,
            202,
            queued,
        )
        .unwrap();
        let committed = Receipt::parse(
            ReceiptKind::SandboxCommand,
            &operation,
            Some(&resource),
            &request,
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
            200,
            applied
        )
        .is_err());
    }
}
