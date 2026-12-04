//! Transport-only admission adapter; the service composes durable admission.
use cmaeg::{
    http::admission::{Admission, Durable},
    ingress::{
        launch::{LaunchOutcome, LaunchRequest},
        routed::VerifiedIngress,
        routing_store::MAX_SOURCE_BYTES,
        IngressState,
    },
};
use cmaeg_core::{
    activity::{ActivityKind, SourceKind},
    channel::{Platform, Source},
    problem::{Problem, ProblemCode},
    routing::RouteError,
};
use tokio::sync::OwnedSemaphorePermit;

pub struct Recording;
pub enum Captured {
    Durable(VerifiedIngress),
    Recording { oversized: bool },
}

impl Admission for Recording {
    type Captured = Captured;

    fn capture(
        state: &IngressState,
        request: &LaunchRequest,
        body: &[u8],
        attributes_signed: bool,
    ) -> Option<Captured> {
        if state.routed.is_some() {
            return Durable::capture(state, request, body, attributes_signed)
                .map(Captured::Durable);
        }
        (!matches!(request.activity.source, SourceKind::Discord { .. })).then_some(
            Captured::Recording {
                oversized: body.len() > MAX_SOURCE_BYTES,
            },
        )
    }

    async fn launch(
        state: &IngressState,
        request: LaunchRequest,
        source: Option<Captured>,
        hold: OwnedSemaphorePermit,
    ) -> (LaunchOutcome, Option<OwnedSemaphorePermit>) {
        if state.routed.is_some() {
            let source = source.and_then(|source| match source {
                Captured::Durable(source) => Some(source),
                Captured::Recording { .. } => None,
            });
            return Durable::launch(state, request, source, hold).await;
        }
        let outcome = match validate(state, &request, source).await {
            Ok(()) => state.launcher.launch(request).await,
            Err(problem) => LaunchOutcome::Refused(problem),
        };
        (outcome, Some(hold))
    }
}

async fn validate(
    state: &IngressState,
    request: &LaunchRequest,
    source: Option<Captured>,
) -> Result<(), Problem> {
    if matches!(request.activity.source, SourceKind::Discord { .. }) {
        return Err(Problem::new(
            ProblemCode::InvalidRequest,
            400,
            "native_discord_verified_inbox_required",
        ));
    }
    if state.profile_revisions_enabled {
        let current = state
            .resolver
            .resolve_current(request.channel.id.as_str())
            .await
            .map_err(|e| e.problem())?;
        if current.version != request.channel.version || current.definition.mutation.is_some() {
            state.resolver.invalidate(request.channel.id.as_str());
            return Err(Problem::new(
                ProblemCode::Conflict,
                409,
                "channel changed before event admission",
            ));
        }
    }
    let Some(Captured::Recording { oversized }) = source else {
        return Err(Problem::new(
            ProblemCode::Internal,
            503,
            "verified_ingress_bytes_unavailable",
        ));
    };
    if oversized {
        return Err(Problem::new(
            ProblemCode::PayloadTooLarge,
            413,
            "routed_event_too_large",
        ));
    }
    let member_join = matches!(
        request.activity.source,
        SourceKind::Telegram { .. }
            | SourceKind::NyxidRelay {
                platform: Platform::Telegram,
                ..
            }
    ) && matches!(&request.activity.kind, ActivityKind::Event { ce, .. } if ce.r#type == "telegram.group_members_joined");
    if member_join {
        return Err(Problem::new(
            ProblemCode::ProviderUnavailable,
            503,
            "telegram_member_join_durable_admission_unavailable",
        ));
    }
    let ordinary = request.consumer.is_none()
        && request.activity.routing.is_none()
        && !matches!(request.activity.kind, ActivityKind::Interaction(_));
    let definition = &request.channel.definition;
    let source = definition.source_of(&request.activity.source);
    if ordinary
        && matches!(request.activity.source, SourceKind::Telegram { .. })
        && matches!(
            source,
            Some(
                Source::Telegram {
                    message_events: true,
                    ..
                } | Source::Telegram {
                    topic_lifecycle: true,
                    ..
                } | Source::Telegram {
                    topic_creation: true,
                    ..
                }
            )
        )
    {
        return Err(Problem::new(
            ProblemCode::ProviderUnavailable,
            503,
            "telegram_message_events_durable_admission_unavailable",
        ));
    }
    if ordinary
        && definition.durable_custom_execution
        && matches!(request.activity.source, SourceKind::Custom)
        && matches!(source, Some(Source::Custom { .. }))
    {
        return Err(Problem::new(
            ProblemCode::ProviderUnavailable,
            503,
            "custom_durable_admission_unavailable",
        ));
    }
    if ordinary {
        cmaeg_core::routing::addressing::validate_legacy_command(
            definition,
            &request.activity,
            source,
        )
        .map_err(|error| {
            Problem::new(
                ProblemCode::AdmissionRefused,
                403,
                match error {
                    RouteError::TargetUnknown(_) => "target_unknown",
                    _ => "routing_admission_refused",
                },
            )
        })?;
    }
    Ok(())
}
