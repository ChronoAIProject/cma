use layer2_core::trigger_domain::LaunchInputProtocolPolicy as _;
mod replay;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use layer2_core::profiles::{SandboxProfileStore, WorkspaceProfileStore};
use layer2_core::sandbox::{SandboxCredentialPrerequisite, SandboxCredentialPrerequisiteError};
use layer2_core::{now_rfc3339, Caller, Capability, LaunchId, SubjectId};

use crate::rules::{
    launch_lookup, reconcile_failed_admission, record_landing_consent, require_launch_enabled,
    require_launch_machine, require_launch_published,
};

use super::launch_service_support::{
    append_resolution_events, connection_error, create_result, request_fingerprint,
    require_launcher, store_error, trigger_error, validate_create_request,
    validate_requirement_identity,
};
pub use super::launch_service_support::{LaunchPolicy, LaunchPolicySource};
use super::LaunchTrustManifest;
use super::{
    Launch, LaunchAdmission, LaunchAuthorityClass, LaunchConfirmation, LaunchConsentSurface,
    LaunchContextReader, LaunchEventKind, LaunchResolution, LaunchSeed, LaunchServiceError,
    LaunchState, LaunchStore, PublicTrigger, PublicTriggerId, RepeatChoice, RequirementsSnapshot,
    ReviewRequirements, ServiceConnectionBroker, TriggerAvailability, TriggerProfileReader,
    TriggerStore,
};

pub(super) const MAX_EXISTING_MESSAGE_EXCERPT_SCALARS: usize = 140;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateOrResumeLaunch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement_id: Option<super::PlacementId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer_origin: Option<String>,
    pub start_if_ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<RepeatChoice>,
    #[serde(skip)]
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartLaunch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust_confirmed_digest: Option<String>,
    #[serde(default)]
    pub acknowledgements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchCreateResult {
    pub launch: Launch,
    pub created: bool,
}

impl LaunchCreateResult {
    pub const fn accepted(&self) -> bool {
        !matches!(self.launch.state, LaunchState::Draft)
    }
}

#[derive(Clone)]
pub struct LaunchService {
    pub(super) admission_policy: super::LaunchAdmissionPolicy,
    pub(super) standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    pub(super) common_first_messages: bool,
    pub(super) definitions: Arc<dyn TriggerStore>,
    pub(super) profile_reader: Arc<dyn TriggerProfileReader>,
    pub(super) sandbox_profiles: Arc<dyn SandboxProfileStore>,
    pub(super) workspace_profiles: Arc<dyn WorkspaceProfileStore>,
    pub(super) launches: Arc<dyn LaunchStore>,
    pub(super) contexts: Arc<dyn LaunchContextReader>,
    pub(super) connections: Arc<dyn ServiceConnectionBroker>,
    pub(super) policy: Arc<dyn LaunchPolicySource>,
    pub(super) credentials: Arc<dyn SandboxCredentialPrerequisite>,
}

impl LaunchService {
    // formal: no decision — Store the supplied Launch ports and install the baseline defaults.
    pub fn new<T, P, L, C, B, S>(
        definitions: Arc<T>,
        profiles: Arc<P>,
        launches: Arc<L>,
        contexts: Arc<C>,
        connections: Arc<B>,
        policy: Arc<S>,
        credentials: Arc<dyn SandboxCredentialPrerequisite>,
    ) -> Arc<Self>
    where
        T: TriggerStore + 'static,
        P: TriggerProfileReader + SandboxProfileStore + WorkspaceProfileStore + 'static,
        L: LaunchStore + 'static,
        C: LaunchContextReader + 'static,
        B: ServiceConnectionBroker + 'static,
        S: LaunchPolicySource + 'static,
    {
        let profile_reader: Arc<dyn TriggerProfileReader> = profiles.clone();
        let sandbox_profiles: Arc<dyn SandboxProfileStore> = profiles.clone();
        let workspace_profiles: Arc<dyn WorkspaceProfileStore> = profiles;
        Arc::new(Self {
            admission_policy: Default::default(),
            common_first_messages: false,
            standing: Arc::new(layer2_core::account_deletion::AvailableAccounts),
            definitions,
            profile_reader,
            sandbox_profiles,
            workspace_profiles,
            launches,
            contexts,
            connections,
            policy,
            credentials,
        })
    }

    // Open proof obligation — Preserve prerequisite refusal kind and its service payload. The async SandboxCredentialPrerequisite port returns opaque legacy error variants; exact typed refusal mapping and service payload projection still need proof. Boundary: launch_service_cases::credential_prerequisite::missing_credential_prerequisite_precedes_service_requirements_and_admission.
    pub(super) async fn require_sandbox_credentials(
        &self,
        owner: &SubjectId,
    ) -> Result<(), LaunchServiceError> {
        self.credentials
            .check(owner)
            .await
            .map_err(|error| match error {
                SandboxCredentialPrerequisiteError::SetupRequired => {
                    LaunchServiceError::CredentialSetupRequired
                }
                SandboxCredentialPrerequisiteError::ConnectionsRequired { services } => {
                    LaunchServiceError::RequirementsNotMet { services }
                }
                SandboxCredentialPrerequisiteError::Unavailable(detail) => {
                    LaunchServiceError::Unavailable(detail)
                }
            })
    }

    pub async fn create_or_resume(
        &self,
        caller: &Caller,
        public_id: &PublicTriggerId,
        request: CreateOrResumeLaunch,
    ) -> Result<LaunchCreateResult, LaunchServiceError> {
        self.create_with_initiator(caller, None, public_id, request)
            .await
    }

    // Open proof obligation — Refuse an invalid supplied principal before Launch admission. CallerContext::validate_principal uses retained authenticated caller evidence; the exact result and its mapping to Forbidden before admission remain open. Boundary: launch_service_cases::initiation::verified_launch_initiator_is_distinct_from_trigger_creator_and_replay_retains_original_actor.
    pub async fn create_or_resume_as(
        &self,
        context: &layer2_core::resource_access::CallerContext,
        public_id: &PublicTriggerId,
        request: CreateOrResumeLaunch,
    ) -> Result<LaunchCreateResult, LaunchServiceError> {
        if !context.validate_principal() {
            return Err(LaunchServiceError::Forbidden);
        }
        self.create_with_initiator(&context.caller, Some(context), public_id, request)
            .await
    }

    // Open proof obligation — Validate authority, replay, publish standing, capability and prerequisites before durable admission. Launch authorization, consent, fingerprint comparison and failure reconciliation are verified. Async LaunchStore, policy, profile and broker calls still need the ordered admission and replay plan and payload contracts. Boundary: launch_service_cases::exact_replay_precedes_mutable_launch_dependencies.
    async fn create_with_initiator(
        &self,
        caller: &Caller,
        context: Option<&layer2_core::resource_access::CallerContext>,
        public_id: &PublicTriggerId,
        request: CreateOrResumeLaunch,
    ) -> Result<LaunchCreateResult, LaunchServiceError> {
        require_launcher(caller)?;
        validate_create_request(&request)?;
        let command_key_hash =
            super::launch_service_support::command_hash(&request.idempotency_key);
        let command_fingerprint = request_fingerprint(public_id, &request)?;
        if let Some(replay) = self
            .replayed_command(
                &caller.subject,
                public_id,
                &command_key_hash,
                &command_fingerprint,
            )
            .await?
        {
            return Ok(replay);
        }
        let result = async {
            let policy = self.policy.current_launch_policy().await?;
            require_launch_enabled(policy.enabled, LaunchServiceError::Disabled)?;
            let trigger = self.public_trigger(public_id).await?;
            let machine = trigger.revision.content.target.machine_included();
            require_launch_machine(
                machine,
                !machine || self.policy.allows_machine(&caller.subject),
                LaunchServiceError::Forbidden,
            )?;
            self.check_visitor_allowance(caller, policy.visitor_launches_per_day)
                .await?;
            let profiles = self
                .profile_reader
                .read_trigger_profiles(&trigger.revision.content.target)
                .await
                .map_err(|error| LaunchServiceError::Unavailable(error.to_string()))?;
            let placement_id = self
                .validated_placement(&trigger, request.placement_id.as_ref())
                .await?;
            let resolved = self
                .resolve(caller, &trigger, &profiles, request.choice)
                .await?;
            let trust = LaunchTrustManifest::resolve(
                self.sandbox_profiles.as_ref(),
                self.workspace_profiles.as_ref(),
                &profiles,
                &resolved.resolution,
                &caller.subject,
            )
            .await?;
            if resolved.resolution.sandbox.is_pending() {
                self.require_sandbox_credentials(&caller.subject).await?;
            }
            let checked_at = now_rfc3339();
            let required_services = match resolved.existing_services.as_ref() {
                Some(services) => services.clone(),
                None => {
                    self.required_services(&caller.subject, &resolved.resolution, &profiles)
                        .await?
                }
            };
            let requirements = RequirementsSnapshot {
                services: self
                    .connections
                    .requirements(&caller.subject, &required_services)
                    .await
                    .map_err(connection_error)?,
                checked_at,
            };
            requirements
                .validate()
                .map_err(|error| LaunchServiceError::Corrupt(error.to_string()))?;
            validate_requirement_identity(&required_services, &requirements)?;
            let review = ReviewRequirements::build(
                &requirements,
                trust.confirmation_digest.clone(),
                trigger.revision.content.consent.always_review,
                false,
            )
            .map_err(|error| LaunchServiceError::Corrupt(error.to_string()))?;
            let now = now_rfc3339();
            let mut launch = Launch::new(LaunchSeed {
                trigger_id: trigger.trigger_id.clone(),
                revision_digest: trigger.revision.digest.clone(),
                public_id: trigger.public_id.clone(),
                owner: caller.subject.clone(),
                authority: if caller.authorization.allows(Capability::CreateSandbox) {
                    LaunchAuthorityClass::SandboxCreator
                } else {
                    LaunchAuthorityClass::Visitor
                },
                placement_id,
                referrer_origin: request.referrer_origin.clone(),
                requirements,
                review,
                trust,
                resolution: resolved.resolution,
                has_first_message: !resolved.existing_agent
                    && !trigger.revision.content.first_message.is_empty(),
                command_key_hash: command_key_hash.clone(),
                command_fingerprint: command_fingerprint.clone(),
                created_at: now.clone(),
            })
            .map_err(|error| LaunchServiceError::InvalidRequest(error.to_string()))?;
            launch.initiation = context
                .map(|context| super::LaunchInitiation::capture(context, &launch))
                .transpose()?;
            if self.common_first_messages {
                launch.input_protocol = Some(super::LaunchInputProtocol::capture(&launch)?);
            }
            let mut events = vec![LaunchEventKind::Created];
            if let Some(choice) = request.choice {
                events.push(LaunchEventKind::RepeatChoiceRecorded { choice });
            }
            append_resolution_events(&launch, &mut events);
            // Starting a no-review Trigger explicitly accepts its frozen configuration.
            // Connection requirements and publisher-required review remain blocking.
            if record_landing_consent(
                request.start_if_ready,
                trigger.revision.content.consent.always_review,
            ) {
                launch
                    .confirm_landing_start(LaunchConfirmation {
                        surface: LaunchConsentSurface::Landing,
                        trust_confirmed_digest: launch.trust.confirmation_digest.clone(),
                        acknowledgements: Vec::new(),
                        confirmed_at: now.clone(),
                    })
                    .map_err(|error| LaunchServiceError::Corrupt(error.to_string()))?;
                events.push(LaunchEventKind::ConfirmationRecorded);
                if launch.review.can_start_now {
                    launch
                        .start_confirmed(now)
                        .map_err(|error| LaunchServiceError::Corrupt(error.to_string()))?;
                    events.push(LaunchEventKind::StateChanged {
                        from: LaunchState::Draft,
                        to: LaunchState::Resolving,
                    });
                }
            }
            let admitted = self
                .launches
                .admit_launch(LaunchAdmission {
                    launch,
                    trigger,
                    events,
                })
                .await
                .map_err(store_error)?;
            Ok(create_result(admitted))
        }
        .await;
        match result {
            Ok(created) => Ok(created),
            Err(original) => reconcile_failed_admission(
                original,
                self.replayed_command(
                    &caller.subject,
                    public_id,
                    &command_key_hash,
                    &command_fingerprint,
                )
                .await,
            ),
        }
    }

    pub(super) async fn public_trigger(
        &self,
        public_id: &PublicTriggerId,
    ) -> Result<PublicTrigger, LaunchServiceError> {
        let trigger = self
            .definitions
            .trigger_by_public_id(public_id)
            .await
            .map_err(trigger_error)?
            .ok_or(LaunchServiceError::TriggerNotFound)?;
        self.require_public_owner(&trigger.owner).await?;
        require_launch_published(
            trigger.availability == TriggerAvailability::Published,
            LaunchServiceError::TriggerRetired,
        )?;
        Ok(trigger)
    }

    // Open proof obligation — Return only an existing live placement for the frozen Trigger. The async TriggerStore query returns a retained aggregate; exact matching placement, retirement and error precedence through collection selection remain open. Boundary: launch_service_cases::request_validation::requested_placements_must_exist_and_remain_live.
    async fn validated_placement(
        &self,
        trigger: &PublicTrigger,
        requested: Option<&super::PlacementId>,
    ) -> Result<Option<super::PlacementId>, LaunchServiceError> {
        let Some(requested) = requested else {
            return Ok(None);
        };
        let aggregate = self
            .definitions
            .trigger(&trigger.trigger_id, &trigger.owner)
            .await
            .map_err(trigger_error)?
            .ok_or_else(|| LaunchServiceError::Corrupt("published Trigger is missing".into()))?;
        aggregate
            .placements
            .iter()
            .find(|placement| {
                crate::rules::live_placement_matches(
                    requested.as_str(),
                    placement.id.as_str(),
                    placement.retired_at.is_some(),
                )
            })
            .map(|placement| Some(placement.id.clone()))
            .ok_or_else(|| LaunchServiceError::InvalidRequest("placement_id is unavailable".into()))
    }

    pub(super) async fn owned(
        &self,
        id: &LaunchId,
        owner: &SubjectId,
    ) -> Result<Launch, LaunchServiceError> {
        launch_lookup(
            self.launches.launch(id, owner).await.map_err(store_error)?,
            LaunchServiceError::NotFound,
        )
    }
}

pub(super) struct ResolvedLaunch {
    pub resolution: LaunchResolution,
    pub existing_agent: bool,
    pub existing_services: Option<Vec<layer2_core::ServiceId>>,
}

impl ResolvedLaunch {
    // formal: no decision — Construct a pending resolution with no existing Agent.
    pub(super) fn pending() -> Self {
        Self::new(LaunchResolution::pending(), false)
    }

    // formal: no decision — Carry the supplied resolution and existing-Agent flag with absent service evidence.
    pub(super) fn new(resolution: LaunchResolution, existing_agent: bool) -> Self {
        Self {
            resolution,
            existing_agent,
            existing_services: None,
        }
    }
}

impl LaunchService {
    /// Only new launch admission selects this protocol. Durable replay wins.
    // formal: no decision — Copy the service references and replace the protocol selection flag.
    pub fn with_common_first_messages(&self, enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            admission_policy: self.admission_policy,
            common_first_messages: enabled,
            standing: self.standing.clone(),
            definitions: self.definitions.clone(),
            profile_reader: self.profile_reader.clone(),
            sandbox_profiles: self.sandbox_profiles.clone(),
            workspace_profiles: self.workspace_profiles.clone(),
            launches: self.launches.clone(),
            contexts: self.contexts.clone(),
            connections: self.connections.clone(),
            policy: self.policy.clone(),
            credentials: self.credentials.clone(),
        })
    }
}
