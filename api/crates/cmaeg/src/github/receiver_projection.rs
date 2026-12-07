use super::*;

pub(super) use cmaeg_github::compact_projection;

pub(super) fn github_launch_request(
    channel: Arc<crate::channels::resolver::ResolvedChannel>,
    app_ref: &str,
    projection: &GithubProjection,
    keys: &cmaeg_core::seal::MasterKeyRing,
    now: i64,
) -> Result<crate::ingress::launch::LaunchRequest, Error> {
    let source = SourceKind::Github {
        app_ref: app_ref.to_owned(),
        installation_id: projection.installation_id,
        repository_id: projection.repository.id,
    };
    let event_id = EventId::new(projection.delivery_id.clone()).map_err(|_| Error::Invalid)?;
    let channel_key = channel.id.to_string();
    let conversation_id = ConversationId::derive(
        keys,
        &channel.id,
        channel.definition.partition.version,
        "github-channel",
    );
    let data = serde_json::to_value(projection).map_err(|_| Error::Unavailable)?;
    let ce = CloudEvent {
        specversion: "1.0".into(),
        id: projection.delivery_id.clone(),
        source: format!(
            "github://app/{}",
            match &source {
                SourceKind::Github { app_ref, .. } => app_ref,
                _ => unreachable!(),
            }
        ),
        r#type: format!("com.github.{}", projection.event),
        time: Some(
            time::OffsetDateTime::from_unix_timestamp(now)
                .map_err(|_| Error::Unavailable)?
                .format(&time::format_description::well_known::Rfc3339)
                .map_err(|_| Error::Unavailable)?,
        ),
        subject: Some(format!(
            "repository:{}/item:{}",
            projection.repository.id, projection.number
        )),
        datacontenttype: Some("application/json".into()),
        dataschema: None,
        data: Some(data),
        extensions: BTreeMap::new(),
    };
    let activity = Activity {
        thread: None,
        schema_version: 1,
        event_id: event_id.clone(),
        kind: ActivityKind::Event {
            ce,
            attachments: Vec::new(),
        },
        actor: Actor {
            id: format!("github:{}", projection.sender.login),
            display_name: None,
            kind: ActorKind::System,
        },
        conversation: ActivityConversation {
            id: channel_key,
            kind: ConversationKind::Channel,
            thread_id: None,
        },
        occurred_at: time::OffsetDateTime::from_unix_timestamp(now)
            .map_err(|_| Error::Unavailable)?
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|_| Error::Unavailable)?,
        source,
        routing: None,
    };
    activity.validate().map_err(|_| Error::Invalid)?;
    let event_ref = EventRef::seal(
        &EventRefPayload {
            telegram_admission: None,
            v: 1,
            activity_sha256: Some(activity_digest(&activity)),
            channel_id: channel.id.clone(),
            record_id: channel.pointer.record_id.clone(),
            event_id: event_id.clone(),
            partition_key: compact_partition_key("github-channel"),
            conversation_id: conversation_id.clone(),
            expires_at: now.saturating_add(7 * 86400),
            reply: ReplyAddress::None,
            consumer: None,
            lineage: None,
        },
        keys,
    )
    .map_err(|_| Error::Unavailable)?;
    Ok(crate::ingress::launch::LaunchRequest {
        channel,
        activity,
        conversation_id,
        event_ref,
        idempotency_key: IdempotencyKey::from_event(&event_id),
        received_at: Instant::now(),
        trace: tracing::Span::current(),
        timing: None,
        consumer: None,
    })
}
