use super::{
    discord_controls_tests::sender as discord_control_sender,
    discord_tests::setup as discord_setup,
    discord_voice_tests::response as discord_voice_response,
    gate::recording::RecordingGate,
    intents::DeliveryOutcome,
    send::SendContext,
    wire_keys::{self, WireContext},
};
use crate::discord::{components_fixture, rest_fixture::Fixture as DiscordFixture};
use crate::media::transform::pcm;
use axum::http::StatusCode;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use bytes::BytesMut;
use cmaeg_core::message::OutboundMessage;
use serde_json::{json, Value};
use std::sync::Arc;

fn multipart_payload_json(body: &[u8]) -> Value {
    let text = String::from_utf8_lossy(body);
    let marker = "name=\"payload_json\"\r\n\r\n";
    let start = text.find(marker).expect("payload_json part") + marker.len();
    let end = text[start..]
        .find("\r\n--")
        .expect("multipart boundary terminator");
    serde_json::from_str(&text[start..start + end]).unwrap()
}

fn wire_ctx<'a>(
    trace: &'a tracing::Span,
    channel: &'a Arc<crate::channels::resolver::ResolvedChannel>,
    gate: &'a RecordingGate,
    operation: Option<&'a str>,
) -> SendContext<'a> {
    SendContext {
        trace,
        channel,
        first_send_done: false,
        gate,
        wire: operation.map(|operation| WireContext {
            operation,
            event_time: Some(1_700_000_000),
        }),
    }
}

#[tokio::test]
async fn discord_text_multipart_and_none_preserve_exact_nonce_and_semantic_equivalence() {
    let op = "op-discord-text-multi";
    let text_msg: OutboundMessage = serde_json::from_value(json!({"text":"exact body"})).unwrap();
    let mut captured_bodies = Vec::new();
    for _ in 0..2 {
        let f = DiscordFixture::new().await;
        let (sender, channel, event) = discord_setup(&f);
        let gate = RecordingGate::new(true);
        let trace = tracing::Span::none();
        let (receipt, _) = sender
            .reply(
                &wire_ctx(&trace, &channel, &gate, Some(op)),
                &event,
                &text_msg,
            )
            .await;
        assert!(matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        let calls = f.memory.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let body: Value = serde_json::from_slice(&calls[0].body).unwrap();
        assert_eq!(body["nonce"], wire_keys::discord_nonce(op, 0));
        assert_eq!(body["enforce_nonce"], true);
        captured_bodies.push(calls[0].body.clone());
    }
    assert_eq!(captured_bodies[0], captured_bodies[1]);

    // Unkeyed (None) omits both nonce and enforce_nonce completely.
    let f = DiscordFixture::new().await;
    let (sender, channel, event) = discord_setup(&f);
    let gate = RecordingGate::new(true);
    let trace = tracing::Span::none();
    let (receipt, _) = sender
        .reply(&wire_ctx(&trace, &channel, &gate, None), &event, &text_msg)
        .await;
    assert!(matches!(
        receipt.delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    let body: Value = serde_json::from_slice(&f.memory.calls.lock().unwrap()[0].body).unwrap();
    assert!(body.get("nonce").is_none());
    assert!(body.get("enforce_nonce").is_none());

    // Multipart chunks (> 2000 chars + attachment on chunk 0): distinct nonce per chunk,
    // identical semantic payload_json & file bytes across two independent Sender instances.
    let long = format!("{} {}", "a".repeat(1900), "b".repeat(400));
    let multi_msg: OutboundMessage = serde_json::from_value(json!({
        "text": long,
        "native_attachments": [{"kind":"file","source":{"type":"base64","data":"AQIDBA=="},"filename":"clip.bin"}]
    }))
    .unwrap();
    let mut run_payloads = Vec::new();
    for _ in 0..2 {
        let f = DiscordFixture::new().await;
        let (sender, channel, event) = discord_setup(&f);
        let gate = RecordingGate::new(true);
        let trace = tracing::Span::none();
        let (receipt, _) = sender
            .reply(
                &wire_ctx(&trace, &channel, &gate, Some("op-discord-chunks")),
                &event,
                &multi_msg,
            )
            .await;
        assert!(matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        let calls = f.memory.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        let p0 = multipart_payload_json(&calls[0].body);
        let p1: Value = serde_json::from_slice(&calls[1].body).unwrap();
        assert_eq!(
            p0["nonce"],
            wire_keys::discord_nonce("op-discord-chunks", 0)
        );
        assert_eq!(p0["enforce_nonce"], true);
        assert!(calls[0].body.windows(4).any(|w| w == [1, 2, 3, 4]));
        assert_eq!(
            p1["nonce"],
            wire_keys::discord_nonce("op-discord-chunks", 1)
        );
        assert_eq!(p1["enforce_nonce"], true);
        assert_ne!(p0["nonce"], p1["nonce"]);
        run_payloads.push((p0, p1));
    }
    assert_eq!(run_payloads[0], run_payloads[1]);
}

#[tokio::test]
async fn discord_controls_and_voice_carry_part_zero_nonce_and_stay_fail_closed() {
    let f = components_fixture::FixtureState::new().await;
    f.rest
        .memory
        .responses
        .lock()
        .unwrap()
        .push_back((StatusCode::OK, json!({"id":"99","type":1})));
    f.rest.respond(
        StatusCode::OK,
        json!({"id":"800","channel_id":"99","author":{"id":"77"}}),
    );
    let sender = discord_control_sender(&f, true);
    let gate = RecordingGate::new(true);
    let trace = tracing::Span::none();
    let (receipt, _) = sender
        .reply(
            &wire_ctx(&trace, &f.channel, &gate, Some("op-discord-ctrl")),
            &f.original,
            &components_fixture::message(false),
        )
        .await;
    assert!(matches!(
        receipt.delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    let calls = f.rest.memory.calls.lock().unwrap().clone();
    let posts: Vec<_> = calls.iter().filter(|c| c.method == "POST").collect();
    assert_eq!(posts.len(), 1);
    let body: Value = serde_json::from_slice(&posts[0].body).unwrap();
    assert_eq!(
        body["nonce"],
        wire_keys::discord_nonce("op-discord-ctrl", 0)
    );
    assert_eq!(body["enforce_nonce"], true);

    // Uncertain control send stays strictly fail-closed (single attempt, Unknown).
    let f_err = components_fixture::FixtureState::new().await;
    f_err
        .rest
        .memory
        .responses
        .lock()
        .unwrap()
        .push_back((StatusCode::OK, json!({"id":"99","type":1})));
    f_err.rest.respond(StatusCode::BAD_GATEWAY, json!({}));
    let sender = discord_control_sender(&f_err, true);
    let gate = RecordingGate::new(true);
    let (receipt, _) = sender
        .reply(
            &wire_ctx(
                &trace,
                &f_err.channel,
                &gate,
                Some("op-discord-ctrl-uncertain"),
            ),
            &f_err.original,
            &components_fixture::message(false),
        )
        .await;
    assert!(matches!(receipt.delivery, DeliveryOutcome::Unknown { .. }));
    let err_posts = f_err
        .rest
        .memory
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.method == "POST")
        .count();
    assert_eq!(err_posts, 1);

    // Discord voice carries part-0 nonce with identical semantic payload_json across two senders;
    // None omits nonce and enforce_nonce.
    let mut wav = BytesMut::zeroed(pcm::WAV_HEADER_BYTES);
    pcm::write_wav_header(&mut wav, 3200);
    wav.extend_from_slice(&[0; 3200]);
    let voice_msg: OutboundMessage = serde_json::from_value(json!({
        "native_attachments": [{"kind":"voice","source":{"type":"base64","data":STANDARD.encode(wav)}}]
    }))
    .unwrap();
    let mut voice_payloads = Vec::new();
    for op in [Some("op-discord-voice"), Some("op-discord-voice"), None] {
        let f = DiscordFixture::new().await;
        f.respond(StatusCode::OK, discord_voice_response("99"));
        let (mut sender, channel, mut event) = discord_setup(&f);
        event.activity_sha256 = Some("a".repeat(64));
        sender.relay = sender.relay.with_native_discord_voice(true);
        let gate = RecordingGate::new(true);
        let (receipt, _) = sender
            .reply(&wire_ctx(&trace, &channel, &gate, op), &event, &voice_msg)
            .await;
        assert!(matches!(
            receipt.delivery,
            DeliveryOutcome::Confirmed { .. }
        ));
        let payload = multipart_payload_json(&f.memory.calls.lock().unwrap()[0].body);
        if let Some(op) = op {
            assert_eq!(payload["nonce"], wire_keys::discord_nonce(op, 0));
            assert_eq!(payload["enforce_nonce"], true);
            voice_payloads.push(payload);
        } else {
            assert!(payload.get("nonce").is_none());
            assert!(payload.get("enforce_nonce").is_none());
        }
    }
    assert_eq!(voice_payloads[0], voice_payloads[1]);
}
