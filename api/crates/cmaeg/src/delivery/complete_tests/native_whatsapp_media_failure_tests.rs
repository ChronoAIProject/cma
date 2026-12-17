use super::*;

#[tokio::test]
async fn native_whatsapp_media_preflight_and_revocation_refuse_before_any_write() {
    for defect in 1..7 {
        let (sender, mut channel, event, graph, _server) = media_setup(vec![]).await;
        let mut message = media_message();
        let gate = RecordingGate::new(defect != 6);
        match defect {
            1 => Arc::make_mut(&mut channel).definition.sources.clear(),
            2 => Arc::make_mut(&mut channel).definition.secrets.whatsapp = None,
            3 => message.native_attachments[0].kind = cmaeg_core::message::NativeMediaKind::Video,
            4 => message.native_attachments[0].filename = Some("wrong.exe".into()),
            5 => message.thread_reply = true,
            6 => {}
            _ => unreachable!(),
        }
        let receipt = send_media(&sender, &channel, &event, &message, &gate).await;
        assert!(
            matches!(
                receipt.delivery,
                DeliveryOutcome::Unsupported | DeliveryOutcome::Rejected { .. }
            ),
            "defect {defect}"
        );
        assert!(graph.calls.lock().unwrap().is_empty());
        assert!(receipt.message_ref.is_none());
    }
}

#[tokio::test]
async fn native_whatsapp_media_only_has_no_placeholder_and_unknown_upload_or_send_stops_batch() {
    for at_upload in [true, false] {
        let mut replies = Vec::new();
        if !at_upload {
            replies.push(answer(json!({"id":"45678"})));
        }
        replies.push(Err(TransportError::Unavailable));
        let (sender, channel, event, graph, _server) = media_setup(replies).await;
        let mut message = media_message();
        message.text = None;
        message.native_attachments.push(attachment("image/png"));
        let receipt = send_media(
            &sender,
            &channel,
            &event,
            &message,
            &RecordingGate::new(true),
        )
        .await;
        assert!(matches!(receipt.delivery, DeliveryOutcome::Unknown { .. }));
        assert!(receipt.message_ref.is_none());
        let calls = graph.calls.lock().unwrap();
        assert_eq!(calls.len(), if at_upload { 1 } else { 2 });
        assert!(calls[0].0.path().ends_with("/media"));
    }
}

#[tokio::test]
async fn native_whatsapp_media_partial_delivery_and_receipt_loss_stop_remaining_uploads() {
    for receipt_loss in [false, true] {
        let replies = if receipt_loss {
            vec![answer(json!({"id":"45678"})), confirmed("wamid.pdf")]
        } else {
            vec![
                confirmed("wamid.text"),
                Ok(HttpReply::new(
                    StatusCode::BAD_REQUEST,
                    b"{\"error\":{\"code\":131053}}".to_vec(),
                )),
            ]
        };
        let (mut sender, channel, event, graph, _server) = media_setup(replies).await;
        let mut message = media_message();
        if receipt_loss {
            message.text = None;
            sender.relay.whatsapp_receipts = Some(Arc::new(Store::new(
                crate::records::RecordClient::new("http://127.0.0.1:1", "fixture").unwrap(),
                sender.keys.clone(),
            )));
        }
        message.native_attachments.push(attachment("image/png"));
        let receipt = send_media(
            &sender,
            &channel,
            &event,
            &message,
            &RecordingGate::new(true),
        )
        .await;
        assert!(matches!(receipt.delivery, DeliveryOutcome::Unknown { .. }));
        assert!(receipt.message_ref.is_none());
        assert_eq!(graph.calls.lock().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn native_whatsapp_media_revocation_after_upload_blocks_recipient_send() {
    let (sender, channel, event, graph, _server) =
        media_setup(vec![answer(json!({"id":"45678"}))]).await;
    let mut message = media_message();
    message.text = None;
    let receipt = send_media(
        &sender,
        &channel,
        &event,
        &message,
        &RevokeAfterUpload(std::sync::atomic::AtomicUsize::new(0)),
    )
    .await;
    assert!(matches!(receipt.delivery, DeliveryOutcome::Rejected { .. }));
    assert_eq!(graph.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn native_whatsapp_audio_uncertainty_receipt_loss_and_revocation_stop_later_effects() {
    for failure in 0..5 {
        let replies = match failure {
            0 => vec![Err(TransportError::Unavailable)],
            1 => vec![
                answer(json!({"id":"45678"})),
                Err(TransportError::Unavailable),
            ],
            2 => vec![answer(json!({"id":"45678"})), confirmed("wamid.audio")],
            3 => vec![answer(json!({"id":"45678"}))],
            4 => vec![
                answer(json!({"id":"45678"})),
                confirmed("wamid.audio"),
                Err(TransportError::Unavailable),
            ],
            _ => unreachable!(),
        };
        let (mut sender, channel, event, graph, _server) = media_setup(replies).await;
        if failure == 2 {
            sender.relay.whatsapp_receipts = Some(Arc::new(Store::new(
                crate::records::RecordClient::new("http://127.0.0.1:1", "fixture").unwrap(),
                sender.keys.clone(),
            )));
        }
        let mut message = media_message();
        message.text = None;
        message.native_attachments = vec![
            attachment("audio/mpeg"),
            attachment("image/png"),
            attachment("application/pdf"),
        ];
        let allowed = RecordingGate::new(true);
        let revoked = RevokeAfterUpload(std::sync::atomic::AtomicUsize::new(0));
        let gate: &dyn crate::delivery::gate::SendGate =
            if failure == 3 { &revoked } else { &allowed };
        let receipt = send_media(&sender, &channel, &event, &message, gate).await;
        if failure == 3 {
            assert!(matches!(receipt.delivery, DeliveryOutcome::Rejected { .. }));
        } else {
            assert!(matches!(receipt.delivery, DeliveryOutcome::Unknown { .. }));
        }
        assert_eq!(
            graph.calls.lock().unwrap().len(),
            match failure {
                0 | 3 => 1,
                4 => 3,
                _ => 2,
            }
        );
        assert!(receipt.message_ref.is_none());
    }
}
