use super::*;
use layer1_public::rest::{AgentLifecycleCreateOutcome, AgentLifecycleCreateSubmission};
use layer2_core::operation_keys::sandbox_shard_id;

pub(super) enum SubmissionOutcome {
    InFlight(AgentLifecycleCreateReceipt),
    Terminal {
        id: String,
        status: u16,
        body: Vec<u8>,
    },
}

#[derive(Debug)]
pub(super) enum SubmissionError {
    PayloadMismatch,
    StaleFence,
    Provisioning(AgentLifecycleProvisioningError),
}

impl From<AgentLifecycleProvisioningError> for SubmissionError {
    fn from(error: AgentLifecycleProvisioningError) -> Self {
        Self::Provisioning(error)
    }
}

impl From<SubmissionError> for AgentLifecycleProvisioningError {
    fn from(error: SubmissionError) -> Self {
        match error {
            SubmissionError::PayloadMismatch => Self::Conflict(
                "idempotency key was already used for a different lifecycle request".into(),
            ),
            SubmissionError::StaleFence => Self::Unavailable,
            SubmissionError::Provisioning(error) => error,
        }
    }
}

impl SubmissionOutcome {
    pub(super) fn legacy_receipt(self) -> AgentLifecycleCreateReceipt {
        match self {
            Self::InFlight(receipt) => receipt,
            Self::Terminal { id, status, body } => {
                debug_assert!(!body.is_empty());
                AgentLifecycleCreateReceipt {
                    id,
                    status: if status < 400 { "ready" } else { "failed" }.into(),
                }
            }
        }
    }
}

impl InlineAgentLifecycle {
    pub(super) async fn submit(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        delegated_credential: Option<&str>,
        request: AgentLifecycleCreateRequest,
        idempotency_key: &str,
        submission: Option<layer1_public::rest::creation_outcomes::Submission>,
    ) -> Result<SubmissionOutcome, SubmissionError> {
        let replay_operation = submission
            .as_ref()
            .and_then(|submission| submission.replay_operation_id.as_deref());
        if layer1_public::rest::creation_outcomes::is_covered_key(idempotency_key)
            && replay_operation.is_none()
            && submission
                .as_ref()
                .is_none_or(|submission| submission.fence.is_none())
        {
            return Err(AgentLifecycleProvisioningError::Unavailable.into());
        }
        if crate::store::canary_key::is_reserved(idempotency_key) {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "The idempotency key is reserved.".into(),
            )
            .into());
        }
        validate_request(&request)?;
        caller
            .authorization
            .allows(Capability::UseOwnSandboxes)
            .then_some(())
            .ok_or(AgentLifecycleProvisioningError::Forbidden)?;
        if request.workspace_id.is_none()
            && request.sandbox_id.is_none()
            && !caller.authorization.allows(Capability::CreateSandbox)
        {
            return Err(AgentLifecycleProvisioningError::Forbidden.into());
        }
        let _authority = self.authority(caller, context)?;
        // Machine allocation remains cohort-gated when an old operation is replayed.
        if request.machine_included {
            self.require_task_experience(caller, &request)?;
        }
        let actor = context.map(|context| &context.actor);
        if let Some(receipt) = self
            .replay_receipt(
                caller,
                actor,
                &request,
                idempotency_key,
                submission.as_ref(),
            )
            .await?
        {
            return Ok(receipt);
        }
        if replay_operation.is_some() {
            return Err(AgentLifecycleProvisioningError::Unavailable.into());
        }
        // A pre-upgrade operation keeps its receipt. No fresh key or child
        // may be allocated when cleanup would leave no title.
        if let Some(reason) = validation::creation_name_error(&request) {
            return Err(AgentLifecycleProvisioningError::Invalid(reason.into()).into());
        }
        if self.tasks.is_closed() {
            return Err(AgentLifecycleProvisioningError::Unavailable.into());
        }
        self.require_task_experience(caller, &request)?;
        if request.repository.as_ref().is_some_and(|repository| {
            repository.operation.is_some() || repository.connection_id.is_some()
        }) && (self.managed_repository_preflight.get() != Some(&true)
            || request.sandbox_id.is_some()
            || request.workspace_id.is_some())
        {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "A selected GitHub connection or operation requires managed repository setup in a new Sandbox.".into(),
            ).into());
        }
        let parent = if request.sandbox_id.is_some() {
            Some(self.contextual_sandbox(caller, actor, &request).await?.id)
        } else if request.workspace_id.is_some() {
            Some(
                self.contextual_workspace(caller, actor, &request)
                    .await?
                    .1
                    .id,
            )
        } else {
            None
        };
        let profile = request.profile.clone().unwrap_or_default();
        let instructions = self
            .session_guidance
            .get()
            .copied()
            .unwrap_or_else(guidance::managed_v3);
        agent_content(&guidance::profile_with_instructions(
            profile.clone(),
            Some(instructions),
        ))?;
        services(&profile.permissions)?;
        if request.machine_included && request.image.is_some() {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "Machine Included selects the deployment desktop image and cannot be combined with an explicit image".into(),
            ).into());
        }
        if let Some(receipt) = self
            .check_capacity(caller, &request, idempotency_key, submission.as_ref())
            .await?
        {
            return Ok(receipt);
        }
        let operation = self
            .admit_operation_in_parent(
                caller,
                context,
                delegated_credential,
                request,
                (idempotency_key, submission),
                (instructions, parent.clone()),
            )
            .await?;
        match operation {
            CreateResult::Created(id) => {
                let shard_id =
                    sandbox_shard_id(parent.as_ref().map_or(id.as_str(), SandboxId::as_str));
                Ok(self.in_flight(id, "queued".into(), shard_id))
            }
            CreateResult::Existing(record) => {
                self.authorize_contextual_replay(
                    caller,
                    actor,
                    &record.input.request,
                    record.sandbox_id.as_deref(),
                )
                .await?;
                let terminal = record
                    .terminal_receipt()
                    .map_err(admission::ingress_replay_error)?;
                let shard_id = record.shard_id.unwrap_or_else(|| {
                    sandbox_shard_id(record.sandbox_id.as_deref().unwrap_or(&record.id))
                });
                Ok(self.project_replay(record.id, record.status, terminal, shard_id))
            }
        }
    }
}

#[async_trait]
impl AgentLifecycleProvisioner for InlineAgentLifecycle {
    async fn submit_creation(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        delegated_credential: Option<&str>,
        input: AgentLifecycleCreateSubmission<'_>,
    ) -> Result<AgentLifecycleCreateOutcome, AgentLifecycleProvisioningError> {
        let outcome = self
            .submit(
                caller,
                context,
                delegated_credential,
                input.request,
                input.idempotency_key,
                input.proof,
            )
            .await;
        match outcome {
            Ok(SubmissionOutcome::InFlight(receipt)) => {
                Ok(AgentLifecycleCreateOutcome::InFlight(receipt))
            }
            Ok(SubmissionOutcome::Terminal { status, body, .. }) => {
                Ok(AgentLifecycleCreateOutcome::Terminal {
                    status,
                    content_type: "application/json".into(),
                    body,
                })
            }
            Err(SubmissionError::PayloadMismatch) => {
                Ok(AgentLifecycleCreateOutcome::IdempotencyPayloadMismatch)
            }
            Err(SubmissionError::StaleFence) => Ok(AgentLifecycleCreateOutcome::StaleFence),
            Err(SubmissionError::Provisioning(error)) => Err(error),
        }
    }

    async fn desktop_capability(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        scope: layer1_public::rest::DesktopCreationScope,
    ) -> Result<
        layer2_core::sandbox::desktop_creation::DesktopCapability,
        AgentLifecycleProvisioningError,
    > {
        self.read_desktop_capability(caller, context, scope).await
    }

    async fn create(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        delegated_credential: Option<&str>,
        request: AgentLifecycleCreateRequest,
        idempotency_key: &str,
    ) -> Result<AgentLifecycleCreateReceipt, AgentLifecycleProvisioningError> {
        self.submit(
            caller,
            context,
            delegated_credential,
            request,
            idempotency_key,
            None,
        )
        .await
        .map(SubmissionOutcome::legacy_receipt)
        .map_err(Into::into)
    }

    async fn create_with_submission(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        delegated_credential: Option<&str>,
        request: AgentLifecycleCreateRequest,
        idempotency_key: &str,
        submission: layer1_public::rest::creation_outcomes::Submission,
    ) -> Result<AgentLifecycleCreateReceipt, AgentLifecycleProvisioningError> {
        self.submit(
            caller,
            context,
            delegated_credential,
            request,
            idempotency_key,
            Some(submission),
        )
        .await
        .map(SubmissionOutcome::legacy_receipt)
        .map_err(Into::into)
    }
}

pub(crate) fn payload_digest(
    request: &AgentLifecycleCreateRequest,
) -> Result<String, layer2_core::StoreError> {
    // Hash only the decoded caller DTO. Serde normalizes wire defaults and the
    // request's nested field map is ordered independently of JSON syntax.
    serde_json::to_vec(request)
        .map(|bytes| layer2_core::operation_keys::ingress_payload_digest(&bytes))
        .map_err(|error| {
            layer2_core::StoreError::Malformed(format!("encode lifecycle input: {error}"))
        })
}

#[test]
fn canonical_ingress_payload_is_stable() {
    let digest = |json: &str| payload_digest(&serde_json::from_str(json).unwrap()).unwrap();
    let first = r#"{"name":"Fixture","template":{"id":"synthetic","version":1,"fields":{"x":"one","y":"two"}}}"#;
    let reordered = r#"{"machine_included":false,"template":{"fields":{"y":"two","x":"one"},"version":1,"id":"synthetic"},"desktop":false,"name":"Fixture"}"#;
    let golden = "306187f4670921a3fb59b605fb98f4c21805626ec3630a3117ca1261dfec5df0";
    assert_eq!(digest(first), golden);
    assert_eq!(digest(reordered), golden);
    assert_ne!(digest(&first.replace("one", "different")), golden);
}

#[cfg(test)]
pub(crate) async fn test_post(
    app: axum::Router,
    key: &str,
    body: &str,
) -> (axum::http::StatusCode, Vec<u8>) {
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;
    let response = app
        .oneshot(
            Request::post("/api/v1/agents")
                .header("content-type", "application/json")
                .header("idempotency-key", key)
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 65_536).await.unwrap();
    (status, bytes.to_vec())
}

#[cfg(test)]
pub(crate) enum ReplayCase {
    Storm,
    Mismatch,
    Terminal,
}

#[cfg(test)]
pub(crate) async fn replay_case(
    db: &mongodb::Database,
    operations: &MongoAgentLifecycleStore,
    facades: [axum::Router; 3],
    covered_key: &str,
    body: &str,
    case: ReplayCase,
) {
    use self::test_post as post;
    use axum::http::StatusCode;
    use mongodb::bson::{doc, Document};
    use serde_json::Value;

    let rows = db.collection::<Document>("agent_lifecycle_operations");
    let owner = SubjectId::new("owner");
    match case {
        ReplayCase::Storm => {
            let responses = futures_util::future::join_all(
                (0..20).map(|n| post(facades[n % 3].clone(), "replay-storm", body)),
            )
            .await;
            let (_, first) = &responses[0];
            let original: Value = serde_json::from_slice(first).unwrap();
            let id = original["id"].as_str().unwrap();
            for (status, bytes) in responses {
                assert_eq!(status, StatusCode::ACCEPTED);
                assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap()["id"], id);
            }
            assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 1);
            let elected = rows.find_one(doc! { "_id": id }).await.unwrap().unwrap();
            let scope = layer2_core::operation_keys::DeterministicKeyTree::ingress_scope_key(
                owner.as_str(),
                "create_agent_lifecycle",
                "replay-storm",
            );
            assert_eq!(elected.get_str("ingress_scope").unwrap(), scope);
            assert_eq!(
                elected.get_str("payload_sha256").unwrap(),
                payload_digest(&serde_json::from_str(body).unwrap()).unwrap(),
            );
            assert!(operations
                .read_for_owner(&SubjectId::new("other-owner"), id)
                .await
                .unwrap()
                .is_none());
            assert!(operations.claim(id).await.unwrap().is_some());
            assert!(operations.claim(id).await.unwrap().is_none());
        }
        ReplayCase::Mismatch => {
            for key in ["replay-mismatch", covered_key] {
                assert_eq!(
                    post(facades[0].clone(), key, body).await.0,
                    StatusCode::ACCEPTED
                );
                let filter = doc! { "owner": owner.as_str(), "key": key };
                let before = rows.find_one(filter.clone()).await.unwrap().unwrap();
                let changed = r#"{"name":"Changed input"}"#;
                assert_eq!(
                    post(facades[1].clone(), key, changed).await.0,
                    StatusCode::UNPROCESSABLE_ENTITY
                );
                assert_eq!(rows.find_one(filter).await.unwrap(), Some(before));
            }
            assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 2);
        }
        ReplayCase::Terminal => {
            for (key, success) in [("replay-terminal", true), (covered_key, false)] {
                let (status, bytes) = post(facades[0].clone(), key, body).await;
                assert_eq!(status, StatusCode::ACCEPTED);
                let created: Value = serde_json::from_slice(&bytes).unwrap();
                let id = created["id"].as_str().unwrap();
                let claimed = operations.claim(id).await.unwrap().unwrap();
                let lease = claimed.lease().unwrap();
                if success {
                    operations.succeed(&lease, "fixture-agent").await.unwrap();
                } else {
                    use layer1_public::rest::creation_outcomes::RefusalCode;
                    let fence = claimed.creation_fence.as_ref().unwrap();
                    assert!(operations
                        .fail_fenced_creation(
                            &owner,
                            &lease,
                            fence,
                            "fixture failure",
                            None,
                            RefusalCode::CreationFailed,
                        )
                        .await
                        .unwrap());
                }
                let record = operations
                    .read_for_owner(&owner, id)
                    .await
                    .unwrap()
                    .unwrap();
                let (status, bytes) = record.terminal_receipt().unwrap().unwrap();
                let expected = (StatusCode::from_u16(status).unwrap(), bytes);
                assert_eq!(
                    expected.0,
                    if success {
                        StatusCode::OK
                    } else {
                        StatusCode::CONFLICT
                    }
                );
                assert_eq!(post(facades[1].clone(), key, body).await, expected);
                assert_eq!(post(facades[2].clone(), key, body).await, expected);
                assert!(operations.claim(id).await.unwrap().is_none());
            }
        }
    }
}

#[cfg(test)]
pub(crate) async fn read_operation(app: &axum::Router, id: &str) -> serde_json::Value {
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;
    let request = Request::get(format!("/api/v1/agent-lifecycle/{id}"))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 65_536).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}
