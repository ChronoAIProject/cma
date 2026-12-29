use layer2_core::{now_rfc3339, Caller, LaunchId};

use crate::rules::{start_consent, start_requirements, StartConsent, StartRequirements};

use super::launch_service_support::{
    connection_error, store_error, trigger_error, validate_requirement_identity,
    validate_start_request,
};
use super::LaunchTrustManifest;
use super::{
    Launch, LaunchCommit, LaunchConfirmation, LaunchConsentSurface, LaunchEvent, LaunchEventKind,
    LaunchPage, LaunchPageRequest, LaunchService, LaunchServiceError, LaunchState,
    RequirementsSnapshot, ReviewRequirements, StartLaunch, TriggerRevision,
    DEFAULT_LAUNCH_EVENT_LIMIT,
};

impl LaunchService {
    // Open proof obligation — Enforce owner, retained consent and refreshed requirement precedence before starting work. Consent and requirement decisions are verified. The async LaunchStore, broker and profile ports plus retained Launch state methods still need the ordered refresh/start/commit plan and exact error mapping. Boundary: launch_service_cases::start_rechecks_requirements_and_requires_the_exact_trust_digest.
    pub async fn start(
        &self,
        caller: &Caller,
        id: &LaunchId,
        request: StartLaunch,
    ) -> Result<Launch, LaunchServiceError> {
        validate_start_request(&request)?;
        if !self.policy.current_launch_policy().await?.enabled {
            return Err(LaunchServiceError::Disabled);
        }
        let mut launch = self.owned(id, &caller.subject).await?;
        if launch.state != LaunchState::Draft {
            return Err(LaunchServiceError::NotStartable);
        }
        let revision = self.launch_revision(&launch).await?;
        if revision.content.target.machine_included()
            && !self.policy.allows_machine(&caller.subject)
        {
            return Err(LaunchServiceError::Forbidden);
        }
        let consent_recorded = match start_consent(
            !launch.confirmations.is_empty(),
            revision.content.consent.always_review,
            !request.acknowledgements.is_empty(),
        ) {
            StartConsent::RequireReview => false,
            StartConsent::UseRecorded => true,
            StartConsent::RefuseMissingPublisherReview => {
                return Err(LaunchServiceError::Corrupt(
                    "Publisher-required review was not completed".into(),
                ));
            }
            StartConsent::RefuseReplacement => {
                return Err(LaunchServiceError::InvalidRequest(
                    "Start cannot replace the recorded landing confirmation".into(),
                ));
            }
        };
        let unconfirmed_digest = if consent_recorded {
            None
        } else {
            launch.trust.confirmation_digest.clone()
        };
        let profiles = self
            .profile_reader
            .read_trigger_profiles(&revision.content.target)
            .await
            .map_err(|error| LaunchServiceError::Unavailable(error.to_string()))?;
        if launch.resolution.sandbox.is_pending() {
            self.require_sandbox_credentials(&caller.subject).await?;
        }
        let required_services = self
            .required_services(&caller.subject, &launch.resolution, &profiles)
            .await?;
        let requirements = RequirementsSnapshot {
            services: self
                .connections
                .requirements(&caller.subject, &required_services)
                .await
                .map_err(connection_error)?,
            checked_at: now_rfc3339(),
        };
        requirements
            .validate()
            .map_err(|error| LaunchServiceError::Corrupt(error.to_string()))?;
        validate_requirement_identity(&required_services, &requirements)?;
        let changed_events = changed_requirement_events(&launch.requirements, &requirements);
        let missing = requirements
            .services
            .iter()
            .filter(|requirement| requirement.needs_connection())
            .map(|requirement| requirement.service.clone())
            .collect::<Vec<_>>();
        let refreshed_review = ReviewRequirements::build(
            &requirements,
            unconfirmed_digest.clone(),
            revision.content.consent.always_review,
            false,
        )
        .map_err(|error| LaunchServiceError::Corrupt(error.to_string()))?;
        match start_requirements(
            !missing.is_empty(),
            launch.review.trust_digest() == unconfirmed_digest.as_deref(),
            launch.review.trust_digest() == request.trust_confirmed_digest.as_deref(),
        ) {
            StartRequirements::Continue => {}
            StartRequirements::RefreshMissing => {
                self.commit_review_refresh(launch, requirements, refreshed_review, changed_events)
                    .await?;
                return Err(LaunchServiceError::RequirementsNotMet { services: missing });
            }
            StartRequirements::RefuseCorruptReview => {
                return Err(LaunchServiceError::Corrupt(
                    "Launch review does not match its trust manifest".into(),
                ));
            }
            StartRequirements::RefreshTrustMismatch => {
                self.commit_review_refresh(launch, requirements, refreshed_review, changed_events)
                    .await?;
                return Err(LaunchServiceError::TrustConfirmationMismatch);
            }
        }
        let trust = LaunchTrustManifest::resolve_version(
            launch.trust.version,
            self.sandbox_profiles.as_ref(),
            self.workspace_profiles.as_ref(),
            &profiles,
            &launch.resolution,
            &caller.subject,
        )
        .await?;
        if !launch.trust.matches_frozen(&trust) {
            return Err(LaunchServiceError::Corrupt(
                "Launch trust manifest no longer matches its frozen profiles".into(),
            ));
        }
        let expected = launch.revision;
        let mut events = changed_events;
        launch.requirements = requirements;
        launch.review = ReviewRequirements {
            needs: Vec::new(),
            can_start_now: true,
        };
        let now = now_rfc3339();
        events.extend(
            launch
                .sync_requirement_step(&now)
                .map_err(|error| LaunchServiceError::Corrupt(error.to_string()))?,
        );
        let started = if consent_recorded {
            launch.start_confirmed(now.clone())
        } else {
            let confirmation = LaunchConfirmation {
                surface: LaunchConsentSurface::Review,
                trust_confirmed_digest: request.trust_confirmed_digest,
                acknowledgements: request.acknowledgements,
                confirmed_at: now.clone(),
            };
            events.push(LaunchEventKind::ConfirmationRecorded);
            if matches!(launch.resolution.agent, super::ResolvedResource::Reused(_)) {
                launch.start_existing(confirmation)
            } else {
                launch.start(confirmation)
            }
        };
        started.map_err(|_| LaunchServiceError::NotStartable)?;
        events.push(LaunchEventKind::StateChanged {
            from: LaunchState::Draft,
            to: LaunchState::Resolving,
        });
        self.launches
            .commit_launch(LaunchCommit {
                expected_revision: expected,
                launch,
                event_at: now,
                events,
            })
            .await
            .map_err(store_error)
    }

    // Open proof obligation — Cancel only a cancellable owned Launch. The retained Launch cancellation transition and async LaunchStore commit still need a state/result and ordered effect contract. Boundary: launch_service_cases::no_review_consent::confirmed_draft_cancellation_does_not_start_work_or_remove_consent.
    pub async fn cancel(
        &self,
        caller: &Caller,
        id: &LaunchId,
    ) -> Result<Launch, LaunchServiceError> {
        let mut launch = self.owned(id, &caller.subject).await?;
        let from = launch.state;
        let expected = launch.revision;
        let now = now_rfc3339();
        launch
            .cancel(now.clone())
            .map_err(|_| LaunchServiceError::NotStartable)?;
        self.launches
            .commit_launch(LaunchCommit {
                expected_revision: expected,
                launch,
                event_at: now,
                events: vec![
                    LaunchEventKind::StateChanged {
                        from,
                        to: LaunchState::Cancelled,
                    },
                    LaunchEventKind::Cancelled,
                ],
            })
            .await
            .map_err(store_error)
    }

    // Open proof obligation — Read only a Launch owned by the supplied caller. Async LaunchStore owner-scoped result and typed missing/store failure conversion still need contracts. Boundary: launch_service_cases::owner_operations_need_ownership_not_current_launch_authority.
    pub async fn read(&self, caller: &Caller, id: &LaunchId) -> Result<Launch, LaunchServiceError> {
        self.owned(id, &caller.subject).await
    }

    // Open proof obligation — List Launches for the supplied caller regardless of current launch capability. Page validation and exact order over retained LaunchStore paging types still need proof; the list query is an async store port. Boundary: launch_service_cases::request_validation::launch_listing_is_owner_scoped_without_current_launch_authority.
    pub async fn list(
        &self,
        caller: &Caller,
        page: &LaunchPageRequest,
    ) -> Result<LaunchPage, LaunchServiceError> {
        page.validate().map_err(store_error)?;
        self.launches
            .list_launches(&caller.subject, page)
            .await
            .map_err(store_error)
    }

    pub async fn requirements(
        &self,
        caller: &Caller,
        id: &LaunchId,
    ) -> Result<RequirementsSnapshot, LaunchServiceError> {
        Ok(self.read(caller, id).await?.requirements)
    }

    pub async fn events(
        &self,
        caller: &Caller,
        id: &LaunchId,
        after: u64,
        limit: Option<u16>,
    ) -> Result<Vec<LaunchEvent>, LaunchServiceError> {
        self.launches
            .launch_events(
                id,
                &caller.subject,
                after,
                limit.unwrap_or(DEFAULT_LAUNCH_EVENT_LIMIT),
            )
            .await
            .map_err(store_error)
    }

    async fn launch_revision(
        &self,
        launch: &Launch,
    ) -> Result<TriggerRevision, LaunchServiceError> {
        let public = self
            .definitions
            .trigger_by_public_id(&launch.public_id)
            .await
            .map_err(trigger_error)?;
        if public.as_ref().is_some_and(|public| {
            public.public_id != launch.public_id || public.trigger_id != launch.trigger_id
        }) {
            return Err(LaunchServiceError::Corrupt(
                "Launch public mapping does not match".into(),
            ));
        }
        let revision = self
            .definitions
            .trigger_revision(&launch.trigger_id, &launch.revision_digest)
            .await
            .map_err(trigger_error)?;
        let Some(revision) = revision else {
            return Err(self
                .missing_launch_input(launch, "Launch immutable revision is missing")
                .await);
        };
        revision
            .validate()
            .map_err(|error| LaunchServiceError::Corrupt(error.to_string()))?;
        if public.is_none() {
            return Err(self
                .missing_launch_input(launch, "Launch public mapping is missing")
                .await);
        }
        if revision.publisher_deleted {
            return Err(LaunchServiceError::TriggerRetired);
        }
        if revision.digest != launch.revision_digest {
            return Err(LaunchServiceError::Corrupt(
                "Launch revision digest does not match".into(),
            ));
        }
        Ok(revision)
    }

    async fn missing_launch_input(&self, launch: &Launch, detail: &str) -> LaunchServiceError {
        match self
            .definitions
            .trigger_publisher_erased(
                &launch.trigger_id,
                &launch.revision_digest,
                &launch.public_id,
            )
            .await
        {
            Ok(true) => LaunchServiceError::TriggerRetired,
            Ok(false) => LaunchServiceError::Corrupt(detail.into()),
            Err(error) => trigger_error(error),
        }
    }

    async fn commit_review_refresh(
        &self,
        mut launch: Launch,
        requirements: RequirementsSnapshot,
        review: ReviewRequirements,
        mut events: Vec<LaunchEventKind>,
    ) -> Result<Launch, LaunchServiceError> {
        let expected_revision = launch.revision;
        let now = now_rfc3339();
        let progress = launch
            .refresh_review(requirements, review, now.clone())
            .map_err(|error| LaunchServiceError::Corrupt(error.to_string()))?;
        events.extend(progress);
        self.launches
            .commit_launch(LaunchCommit {
                expected_revision,
                launch,
                event_at: now,
                events,
            })
            .await
            .map_err(store_error)
    }
}

fn changed_requirement_events(
    previous: &RequirementsSnapshot,
    refreshed: &RequirementsSnapshot,
) -> Vec<LaunchEventKind> {
    refreshed
        .services
        .iter()
        .filter(|refreshed| {
            previous
                .services
                .iter()
                .find(|previous| previous.service == refreshed.service)
                .is_none_or(|previous| previous.state != refreshed.state)
        })
        .map(|refreshed| LaunchEventKind::RequirementChanged {
            service: refreshed.service.clone(),
            state: refreshed.state,
        })
        .collect()
}
