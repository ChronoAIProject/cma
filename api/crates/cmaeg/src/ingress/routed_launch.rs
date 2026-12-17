//! Verified transport dispatch and bounded source capture.
use super::*;

#[cfg(test)]
#[path = "routed_launch_tests.rs"]
mod tests;

impl IngressState {
    /// Native inbox work is acknowledged only by durable routed admission.
    /// In particular, missing/disabled routing must never reach the legacy launcher.
    pub(crate) async fn launch_native_verified(
        &self,
        verified: crate::discord::VerifiedInboxLaunch,
        _hold: OwnedSemaphorePermit,
    ) -> LaunchOutcome {
        let request = verified.request;
        let native_interaction = crate::ingress::native_interaction::shape(&request.activity);
        if !matches!(
            request.activity.source,
            cmaeg_core::activity::SourceKind::Discord { .. }
        ) {
            return LaunchOutcome::Refused(Problem::new(
                ProblemCode::InvalidRequest,
                400,
                "native_discord_source_required",
            ));
        }
        let Some(routing) = self
            .routed
            .as_ref()
            .filter(|_| ordinary(&request) || native_interaction)
        else {
            return LaunchOutcome::Refused(Problem::new(
                ProblemCode::ProviderUnavailable,
                503,
                "native_discord_durable_admission_unavailable",
            ));
        };
        let source = VerifiedIngress {
            quote: crate::ingress::quoted_context::Intake::Pinned(verified.quote_projection),
            oversized: verified.source_bytes.len() > MAX_SOURCE_BYTES,
            body: verified.source_bytes,
            attributes_signed: true,
            received_at: Some(verified.received_at),
        };
        match routing
            .admit(
                &request,
                source,
                self.activity.as_ref(),
                native_interaction,
                None,
            )
            .await
        {
            Ok(Some(outcome @ LaunchOutcome::Admitted { .. })) => outcome,
            Ok(_) => LaunchOutcome::Refused(Problem::new(
                ProblemCode::AdmissionRefused,
                422,
                "native_discord_routing_required",
            )),
            Err(problem) => LaunchOutcome::Refused(problem),
        }
    }
    pub fn capture_routed(
        &self,
        request: &LaunchRequest,
        body: &[u8],
        attributes_signed: bool,
    ) -> Option<VerifiedIngress> {
        if matches!(
            request.activity.source,
            cmaeg_core::activity::SourceKind::Discord { .. }
        ) {
            return None;
        }
        let configured = self.routed.is_some();
        #[cfg(test)]
        let configured = configured || self.test_routed_admission;
        configured.then(|| VerifiedIngress {
            quote: if matches!(
                request.activity.source,
                cmaeg_core::activity::SourceKind::Telegram { .. }
            ) {
                crate::ingress::quoted_context::Intake::Candidate(
                    serde_json::from_slice(body).ok().and_then(|raw| {
                        crate::ingress::quoted_context::telegram(&raw, &request.activity)
                    }),
                )
            } else {
                crate::ingress::quoted_context::Intake::Legacy
            },
            body: if body.len() <= MAX_SOURCE_BYTES {
                body.to_vec()
            } else {
                Vec::new()
            },
            oversized: body.len() > MAX_SOURCE_BYTES,
            attributes_signed,
            received_at: None,
        })
    }
    /// Holds bounded ingress capacity until durable admission is confirmed.
    /// It never acknowledges a partial upload or starts a detached provider call.
    pub async fn launch_verified(
        &self,
        request: LaunchRequest,
        source: Option<VerifiedIngress>,
        hold: OwnedSemaphorePermit,
    ) -> LaunchOutcome {
        self.launch_verified_with_remaining_permit(request, source, hold)
            .await
            .0
    }

    /// Return the ingress slot after durable admission or refusal.
    pub(crate) async fn launch_verified_with_remaining_permit(
        &self,
        request: LaunchRequest,
        source: Option<VerifiedIngress>,
        hold: OwnedSemaphorePermit,
    ) -> (LaunchOutcome, Option<OwnedSemaphorePermit>) {
        let outcome = self
            .admit_verified(&request, source)
            .await
            .unwrap_or_else(LaunchOutcome::Refused);
        (outcome, Some(hold))
    }

    async fn admit_verified(
        &self,
        request: &LaunchRequest,
        source: Option<VerifiedIngress>,
    ) -> Result<LaunchOutcome, Problem> {
        if let Some(routing) = &self.routed {
            routing.require_running()?;
        }
        if matches!(
            request.activity.source,
            cmaeg_core::activity::SourceKind::Discord { .. }
        ) {
            return Err(Problem::new(
                ProblemCode::InvalidRequest,
                400,
                "native_discord_verified_inbox_required",
            ));
        }
        if self.profile_revisions_enabled {
            let current = self
                .resolver
                .resolve_current(request.channel.id.as_str())
                .await
                .map_err(|error| error.problem())?;
            if current.version != request.channel.version || current.definition.mutation.is_some() {
                self.resolver.invalidate(request.channel.id.as_str());
                return Err(Problem::new(
                    ProblemCode::Conflict,
                    409,
                    "channel changed before event admission",
                ));
            }
        }
        #[cfg(test)]
        if self.test_routed_admission && self.routed.is_none() {
            return test_support::admit(self, request, source).await;
        }
        let routing = self.routed.as_ref().ok_or_else(|| {
            Problem::new(
                ProblemCode::ProviderUnavailable,
                503,
                "routed_admission_unavailable",
            )
        })?;
        let source = source.ok_or_else(|| {
            Problem::new(
                ProblemCode::Internal,
                503,
                "verified_ingress_bytes_unavailable",
            )
        })?;
        // Direct replay also restores an ordinary winner after routing is removed.
        // Quote projections still need their retained version before that lookup.
        if ordinary(request)
            && (request.channel.definition.routing.is_some()
                || !matches!(source.quote, crate::ingress::quoted_context::Intake::Legacy))
        {
            if let Some(outcome) = routing
                .admit(request, source.clone(), self.activity.as_ref(), false, None)
                .await?
            {
                return Ok(outcome);
            }
        }
        if crate::ingress::telegram::member_joins::is_member_join(&request.activity) {
            return Err(Problem::new(
                ProblemCode::ProviderUnavailable,
                503,
                "telegram_member_join_durable_admission_unavailable",
            ));
        }
        if ordinary(request) && telegram::opted_in(request) {
            return Err(Problem::new(
                ProblemCode::ProviderUnavailable,
                503,
                "telegram_message_events_durable_admission_unavailable",
            ));
        }
        if let Some(refusal) = custom::refusal(request) {
            return Ok(refusal);
        }
        routing
            .admit_direct(request, source, self.activity.as_ref())
            .await
    }
}

impl RoutedIngress {
    pub(super) fn require_running(&self) -> Result<(), Problem> {
        if self
            .tracker
            .as_ref()
            .is_some_and(|tracker| tracker.is_draining())
        {
            return Err(Problem::new(ProblemCode::Draining, 503, "draining"));
        }
        Ok(())
    }

    /// The connection outbox supplies the authenticated, canonical system activity.
    pub(crate) async fn admit_system_completion(
        &self,
        request: &LaunchRequest,
        observer: &dyn ActivityObserver,
    ) -> LaunchOutcome {
        if !matches!(&request.activity.kind, ActivityKind::Event { ce, .. }
            if ce.r#type == "gateway.connection.ready")
            || request.activity.actor.kind != cmaeg_core::activity::ActorKind::System
        {
            return LaunchOutcome::Refused(admission_problem(AdmissionError::Invalid));
        }
        let body = match serde_json::to_value(&request.activity) {
            Ok(value) => cmaeg_core::profile::canonical_json(value).into_bytes(),
            Err(_) => return LaunchOutcome::Refused(admission_problem(AdmissionError::Invalid)),
        };
        let source = VerifiedIngress {
            oversized: body.len() > MAX_SOURCE_BYTES,
            body,
            quote: crate::ingress::quoted_context::Intake::Legacy,
            attributes_signed: true,
            received_at: None,
        };
        self.admit_direct(request, source, observer)
            .await
            .unwrap_or_else(LaunchOutcome::Refused)
    }

    pub(crate) fn completion_launcher(
        self: &Arc<Self>,
        observer: Arc<dyn ActivityObserver>,
    ) -> Arc<dyn super::super::launch::TurnLauncher> {
        Arc::new(CompletionLauncher {
            routed: self.clone(),
            observer,
        })
    }
}

struct CompletionLauncher {
    routed: Arc<RoutedIngress>,
    observer: Arc<dyn ActivityObserver>,
}
impl super::super::launch::TurnLauncher for CompletionLauncher {
    fn launch(&self, request: LaunchRequest) -> futures_util::future::BoxFuture<'_, LaunchOutcome> {
        Box::pin(async move {
            self.routed
                .admit_system_completion(&request, self.observer.as_ref())
                .await
        })
    }
}

impl super::RoutedIngress {
    pub(super) fn admission_time(&self, request: &super::LaunchRequest) -> (i64, i64) {
        (
            (self.clock)(),
            (self.clock_ms)().saturating_sub(
                request
                    .received_at
                    .elapsed()
                    .as_millis()
                    .try_into()
                    .unwrap_or(i64::MAX),
            ),
        )
    }
}
