use super::{check_retained_control_output, current_attachment_identity, pin_attachment_stream};
use crate::AdapterError;

pub(in crate::hosted) fn validate_attachment_ready(
    declaration: tokio_tungstenite::tungstenite::Message,
    validate_ready: impl FnOnce(
        tokio_tungstenite::tungstenite::Message,
    ) -> crate::Result<Option<uuid::Uuid>>,
) -> crate::Result<(Option<uuid::Uuid>, Option<u64>)> {
    let boundary = current_attachment_identity()
        .map(|identity| validated_retained_boundary(&declaration, identity.stream_id))
        .transpose()?;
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
pub(in crate::hosted) fn validated_retained_boundary(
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
    let valid_digest = match boundary.acknowledged_through {
        0 => evidence.acknowledged_payload_sha256.is_none(),
        _ => evidence
            .acknowledged_payload_sha256
            .as_deref()
            .is_some_and(super::super::reply::valid_sha256),
    };
    if stream.is_nil()
        || expected_stream.is_some_and(|expected| expected != stream)
        || boundary.acknowledged_through.checked_add(1) != Some(boundary.first_retained)
        || boundary.acknowledged_through > boundary.observed_through
        || !valid_digest
        || !check_retained_control_output(
            &boundary,
            evidence.acknowledged_payload_sha256.as_deref(),
        )
    {
        return Err(invalid());
    }
    Ok((stream, boundary.first_retained))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        use super::super::{with_retained_control_output, RetainedControlOutput};
        with_retained_control_output(Some(RetainedControlOutput::Committed(checkpoint)), async {
            assert_eq!(
                validated_retained_boundary(
                    &ready(stream, 3, 5, Some("b".repeat(64))),
                    Some(stream)
                )
                .unwrap(),
                (stream, 4)
            );
            assert_eq!(
                validated_retained_boundary(
                    &ready(stream, 4, 5, Some(digest.clone())),
                    Some(stream)
                )
                .unwrap(),
                (stream, 5)
            );
            for bad in [
                ready(uuid::Uuid::new_v4(), 4, 5, Some(digest.clone())),
                ready(stream, 5, 6, Some(digest.clone())),
                ready(stream, 3, 3, Some(digest)),
                ready(stream, 4, 5, Some("b".repeat(64))),
            ] {
                assert!(validated_retained_boundary(&bad, Some(stream)).is_err());
            }
        })
        .await;
        with_retained_control_output(
            Some(RetainedControlOutput::Uncommitted { stream_id: None }),
            async {
                assert!(validated_retained_boundary(&ready(stream, 0, 1, None), None).is_ok());
                assert!(validated_retained_boundary(
                    &ready(stream, 1, 1, Some("a".repeat(64))),
                    Some(stream)
                )
                .is_err());
            },
        )
        .await;
    }
}
