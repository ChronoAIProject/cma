use super::{check_retained_control_output, current_attachment_identity, pin_attachment_stream};
use crate::AdapterError;

pub(in crate::hosted) async fn validate_attachment_ready(
    declaration: tokio_tungstenite::tungstenite::Message,
    validate_ready: impl FnOnce(
        tokio_tungstenite::tungstenite::Message,
    ) -> crate::Result<Option<uuid::Uuid>>,
) -> crate::Result<(Option<uuid::Uuid>, Option<u64>)> {
    let boundary = match current_attachment_identity() {
        Some(identity) => {
            Some(validated_retained_boundary(&declaration, identity.stream_id).await?)
        }
        None => None,
    };
    let stream = validate_ready(declaration)?;
    if let Some((confirmed_stream, first_cursor)) = boundary {
        if stream != Some(confirmed_stream) {
            return Err(AdapterError::Rejected(
                "runtime Ready changed the retained output stream".into(),
            ));
        }
        pin_attachment_stream(confirmed_stream)?;
        return Ok((stream, Some(first_cursor - 1)));
    }
    Ok((stream, None))
}

// formal: blocked — Astra, Runtime Ready decoding. Validate the original receipt and the scoped durable cursor before opening any reader. | hosted::hosted_control_transport::attachment_ready::tests::retained_control_output_must_cover_the_committed_cursor
pub(in crate::hosted) async fn validated_retained_boundary(
    declaration: &tokio_tungstenite::tungstenite::Message,
    expected_stream: Option<uuid::Uuid>,
) -> crate::Result<(uuid::Uuid, u64)> {
    use crate::agent_capacity_recovery::RetainedOutputBoundary;
    use tokio_tungstenite::tungstenite::Message;

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ReadyEvidence {
        reattached_output: RetainedOutputEvidence,
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct RetainedOutputEvidence {
        boundary: RetainedOutputBoundary,
        acknowledged_payload_sha256: Option<String>,
    }

    let invalid =
        || AdapterError::Rejected("runtime Ready has invalid retained output evidence".into());
    let Message::Text(text) = declaration else {
        return Err(invalid());
    };
    if text.len() > 4096 {
        return Err(invalid());
    }
    let ready: ReadyEvidence = serde_json::from_str(text).map_err(|_| invalid())?;
    let evidence = ready.reattached_output;
    let boundary = evidence.boundary;
    let stream = uuid::Uuid::parse_str(&boundary.stream_id).map_err(|_| invalid())?;
    let digest = evidence.acknowledged_payload_sha256.as_deref();
    if !super::super::retained_output_identity::retained_ready_matches(
        !stream.is_nil(),
        expected_stream.is_none_or(|expected| expected == stream),
        boundary.acknowledged_through,
        boundary.first_retained,
        boundary.observed_through,
        digest.is_some(),
        digest.is_some_and(super::super::reply::valid_sha256),
    ) {
        return Err(invalid());
    }
    check_retained_control_output(&boundary, digest, None).await?;
    Ok((stream, boundary.first_retained))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_control_output_position_preserves_exact_coordinates() {
        use super::super::RetainedControlOutput;

        let absent = RetainedControlOutput::Uncommitted { stream_id: None };
        let uncommitted = RetainedControlOutput::Uncommitted {
            stream_id: Some("first-stream".into()),
        };
        let committed = RetainedControlOutput::Committed(crate::RuntimeOutputSource {
            stream_id: "retained-stream".into(),
            cursor: 37,
            native_conversation_id: "conversation".into(),
            payload_sha256: "stored-digest".into(),
        });
        assert_eq!(absent.position(), (None, 0, None));
        assert_eq!(uncommitted.position(), (Some("first-stream"), 0, None));
        assert_eq!(
            committed.position(),
            (Some("retained-stream"), 37, Some("stored-digest"))
        );
    }

    #[tokio::test]
    async fn retained_control_output_must_cover_the_committed_cursor() {
        let stream = uuid::Uuid::new_v4();
        let digest = "a".repeat(64);
        let checkpoint = crate::RuntimeOutputSource {
            stream_id: stream.to_string(),
            cursor: 4,
            native_conversation_id: "conversation".into(),
            payload_sha256: digest.clone(),
        };
        let ready = |id: uuid::Uuid, ack: u64, through: u64, ack_digest: Option<String>| {
            tokio_tungstenite::tungstenite::Message::Text(
                serde_json::json!({
                    "reattachedOutput": {
                        "boundary": {
                            "stream_id": id.to_string(), "acknowledged_through": ack,
                            "first_retained": ack + 1, "observed_through": through,
                        },
                        "acknowledgedPayloadSha256": ack_digest,
                    },
                })
                .to_string()
                .into(),
            )
        };
        use super::super::{
            with_retained_control_output, RetainedControlCheck, RetainedControlOutput,
        };
        use std::sync::Arc;

        let current_checkpoint = crate::RuntimeOutputSource {
            cursor: 5,
            payload_sha256: "b".repeat(64),
            ..checkpoint.clone()
        };
        let check = Arc::new(RetainedControlCheck::new(
            RetainedControlOutput::Committed(checkpoint),
            Some("approval-a".into()),
            move || {
                let output = current_checkpoint.clone();
                async move { Ok(RetainedControlOutput::Committed(output)) }
            },
        ));
        with_retained_control_output(Some(check), async {
            assert_eq!(
                validated_retained_boundary(
                    &ready(stream, 5, 6, Some("b".repeat(64))),
                    Some(stream)
                )
                .await
                .unwrap(),
                (stream, 6)
            );
            assert!(validated_retained_boundary(
                &ready(stream, 4, 6, Some(digest.clone())),
                Some(stream)
            )
            .await
            .is_ok());
            for bad in [
                ready(stream, 4, 6, Some("c".repeat(64))),
                ready(uuid::Uuid::new_v4(), 4, 5, Some(digest.clone())),
                ready(stream, 6, 7, Some(digest.clone())),
                ready(stream, 3, 3, Some(digest.clone())),
                ready(stream, 5, 6, Some(digest)),
            ] {
                assert!(validated_retained_boundary(&bad, Some(stream))
                    .await
                    .is_err());
            }
            let boundary = crate::agent_capacity_recovery::RetainedOutputBoundary {
                stream_id: stream.to_string(),
                acknowledged_through: 5,
                first_retained: 6,
                observed_through: 6,
            };
            assert!(
                check_retained_control_output(&boundary, None, Some(Some("approval-a")))
                    .await
                    .is_ok()
            );
            assert!(
                check_retained_control_output(&boundary, None, Some(Some("approval-b")))
                    .await
                    .is_err()
            );
            assert!(check_retained_control_output(&boundary, None, Some(None))
                .await
                .is_err());
        })
        .await;
    }
}
