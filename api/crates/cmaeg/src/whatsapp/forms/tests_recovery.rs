use super::{service::FormPreparationState, test_fixture::*, Error};
use crate::delivery::intents::DeliveryOutcome;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn gate_off_keeps_status_and_bound_callbacks_but_consent_withdrawal_revokes() {
    let mut f = Fixture::new(false).await;
    let card = f.ready().await;
    f.commit(&card, "commit").await.unwrap();
    f.forms.issuance_enabled = false;
    f.forms.provisioner.writes_enabled = false;
    assert!(matches!(
        f.forms
            .status(&f.base.channel, &f.base.event)
            .await
            .unwrap()
            .state,
        FormPreparationState::Delivery { .. }
    ));
    f.base
        .store
        .consume_whatsapp_flow(&f.base.channel, &f.callback(&card))
        .await
        .unwrap();
    if let cmaeg_core::channel::Source::Whatsapp { forms_enabled, .. } =
        &mut std::sync::Arc::make_mut(&mut f.base.channel)
            .definition
            .sources[0]
    {
        *forms_enabled = false;
    }
    f.base.save_channel();
    assert!(f
        .forms
        .status(&f.base.channel, &f.base.event)
        .await
        .is_err());
}

#[tokio::test]
async fn confirmed_unbound_lost_ack_recovers_locally_without_a_second_send() {
    let f = Fixture::new(false).await;
    let card = f.ready().await;
    f.base.server.fault_after(card.id.clone(), true, true, 1);
    assert!(f.commit(&card, "commit").await.is_err());
    let page = f
        .base
        .store
        .whatsapp_flow_recovery_page(None)
        .await
        .unwrap();
    assert!(page.cards.iter().any(|(id, _)| id == &card.id));
    f.base
        .store
        .recover_whatsapp_flow_binding(&card.id)
        .await
        .unwrap();
    assert!(matches!(
        f.commit(&card, "commit").await.unwrap().delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    assert_eq!(f.graph.calls.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn expired_commit_budget_cannot_cross_the_attempt_boundary() {
    let f = Fixture::new(false).await;
    let card = f.ready().await;
    assert_eq!(
        f.forms
            .commit(
                &f.base.channel,
                &f.base.event,
                &message(),
                &card.native_whatsapp_flow.as_ref().unwrap().preparation_ref,
                "commit",
                tokio::time::Instant::now()
            )
            .await
            .unwrap_err(),
        Error::Unavailable
    );
    assert_eq!(f.graph.calls.load(Ordering::SeqCst), 0);
    assert!(matches!(
        f.forms
            .status(&f.base.channel, &f.base.event)
            .await
            .unwrap()
            .state,
        FormPreparationState::Ready { .. }
    ));
}
#[tokio::test]
async fn completion_retention_survives_original_event_expiry_and_admission_marker_gap() {
    use crate::ingress::{launch::LaunchRequest, routing_store::Candidate};
    let mut f = Fixture::new(false).await;
    f.base.event.expires_at = crate::interactions::whatsapp_native_fixture::now() + 2;
    f.base.context.event_ref = cmaeg_core::seal::EventRef::seal(
        &f.base.event,
        &crate::ingress::routing_plan::fixture::keys(),
    )
    .unwrap();
    let card = f.ready().await;
    f.commit(&card, "commit").await.unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let callback = f.callback(&card);
    f.base
        .store
        .consume_whatsapp_flow(&f.base.channel, &callback)
        .await
        .unwrap();
    let pending = f
        .base
        .store
        .whatsapp_flow_pending(&card.id, &f.base.channel)
        .await
        .unwrap();
    let request = LaunchRequest {
        channel: f.base.channel.clone(),
        activity: pending.activity.clone(),
        conversation_id: pending.event.conversation_id.clone(),
        event_ref: pending.reference.clone(),
        consumer: pending.event.consumer.clone(),
        idempotency_key: cmaeg_core::ids::IdempotencyKey::from_event(&pending.activity.event_id),
        received_at: std::time::Instant::now(),
        trace: tracing::Span::none(),
        timing: None,
    };
    let keys = crate::ingress::routing_plan::fixture::keys();
    let now = crate::interactions::whatsapp_native_fixture::now();
    let plan = crate::ingress::native_interaction::plan(&request, &keys, now).unwrap();
    let bytes = serde_json::to_vec(&callback).unwrap();
    let candidate =
        Candidate::prepare_native_interaction(&request, &plan, &bytes, &keys, now).unwrap();
    let admitted = f.base.server.store().admit(&candidate).await.unwrap();
    assert_eq!(
        serde_json::to_value(&admitted).unwrap()["kind"],
        "native_whatsapp_flow_interaction_v1"
    );
    assert_eq!(
        f.base.server.store().admit(&candidate).await.unwrap(),
        admitted
    );
    f.base.server.fault(card.id.clone(), true, true);
    assert!(f.base.store.whatsapp_flow_admitted(&card.id).await.is_err());
    f.base.store.whatsapp_flow_admitted(&card.id).await.unwrap();
    assert!(
        f.base
            .store
            .whatsapp_flow_pending(&card.id, &f.base.channel)
            .await
            .unwrap()
            .admitted
    );
}

#[test]
fn forms_consent_does_not_change_existing_group_or_control_source_hashes() {
    use cmaeg_core::channel::Source;

    let credentials = crate::whatsapp::tests::credentials();
    // Pre-Forms Source declaration order, including the omitted empty group list.
    // Literal old hashes catch Value reserialization under either serde map mode.
    for (old_bytes, old_revision) in [
        (
            r#"{"type":"whatsapp","app_id":"12345","waba_id":"23456","phone_number_id":"34567","admission":{"type":"all"}}"#,
            "91a95dc31924cb62c63abd9cb55b44f8cb952dc2ac48ed51732aa27c8c22b5d5",
        ),
        (
            r#"{"type":"whatsapp","group_ids":["group_A+/=="],"app_id":"12345","waba_id":"23456","phone_number_id":"34567","admission":{"type":"all"}}"#,
            "6159db7c7aa9f87c3b22728e60a66ddad56e532698a97ad547c3f2f4dbcb7f14",
        ),
    ] {
        let original: Source = serde_json::from_str(old_bytes).unwrap();
        for enabled in [false, true] {
            let mut source = original.clone();
            let Source::Whatsapp {
                forms_enabled,
                message_events,
                ..
            } = &mut source
            else {
                panic!();
            };
            *forms_enabled = enabled;
            *message_events = enabled;
            assert_eq!(crate::whatsapp::legacy_source(&source), original);
            assert_eq!(
                serde_json::to_string(&crate::whatsapp::legacy_source(&source)).unwrap(),
                old_bytes
            );
            assert_eq!(
                crate::whatsapp::group_revision(&source, &credentials),
                old_revision
            );
            // Normalizing a copy must not withdraw the caller's Forms consent.
            assert!(
                matches!(source, Source::Whatsapp { forms_enabled, .. } if forms_enabled == enabled)
            );
        }
    }
}

#[test]
fn pre_forms_group_replies_survive_consent_changes_but_not_source_or_credential_changes() {
    use cmaeg_core::{
        channel::{whatsapp::WhatsappGroupReply, AdmissionPolicy, Secret, Source},
        seal::ReplyAddress,
    };

    let address = ReplyAddress::WhatsappGroup(WhatsappGroupReply {
        revision: "6159db7c7aa9f87c3b22728e60a66ddad56e532698a97ad547c3f2f4dbcb7f14".into(),
        app_id: "12345".into(),
        waba_id: "23456".into(),
        phone_number_id: "34567".into(),
        group_id: "group_A+/==".into(),
        participant_id: "447700900123".into(),
        message_id: "wamid.original".into(),
    });
    for enabled in [false, true] {
        let mut definition =
            crate::channels::definition::fixture::with_agent_key("legacy-group-fixture");
        let mut source = crate::whatsapp::tests::source();
        let Source::Whatsapp {
            forms_enabled,
            group_ids,
            ..
        } = &mut source
        else {
            panic!();
        };
        *forms_enabled = enabled;
        *group_ids = vec!["group_A+/==".into()];
        definition.sources = vec![source];
        definition.secrets.whatsapp = Some(crate::whatsapp::tests::credentials());
        assert!(crate::whatsapp::credentials(&definition, &address).is_some());

        for change in 0..5 {
            let mut changed = definition.clone();
            match change {
                0 => {
                    let Source::Whatsapp { group_ids, .. } = &mut changed.sources[0] else {
                        panic!()
                    };
                    // Original group remains admitted, so refusal must bind the revision.
                    group_ids.push("another_group".into());
                }
                1 => {
                    let Source::Whatsapp { admission, .. } = &mut changed.sources[0] else {
                        panic!()
                    };
                    *admission = AdmissionPolicy::Allowlist {
                        sender_ids: vec!["447700900123".into()],
                    };
                }
                2 => {
                    changed.secrets.whatsapp.as_mut().unwrap().app_secret =
                        Secret::new("rotated-fixture-app")
                }
                3 => {
                    changed.secrets.whatsapp.as_mut().unwrap().access_token =
                        Secret::new("rotated-fixture-access")
                }
                _ => {
                    changed.secrets.whatsapp.as_mut().unwrap().verify_token =
                        Secret::new("rotated-fixture-verify")
                }
            }
            assert!(
                crate::whatsapp::credentials(&changed, &address).is_none(),
                "change {change}"
            );
        }
    }
}
#[tokio::test]
async fn real_preparation_reopens_only_the_exact_selected_durable_event() {
    use crate::ingress::{
        launch::LaunchRequest,
        routing_plan::{self, OrdinaryPlan, RoutingOptions},
        routing_store::Candidate,
    };
    let mut f = Fixture::new(false).await;
    let keys = crate::ingress::routing_plan::fixture::keys();
    let now = crate::interactions::whatsapp_native_fixture::now();
    let request = LaunchRequest {
        channel: f.base.channel.clone(),
        activity: f.base.context.activity.clone(),
        conversation_id: f.base.event.conversation_id.clone(),
        event_ref: f.base.context.event_ref.clone(),
        consumer: None,
        idempotency_key: cmaeg_core::ids::IdempotencyKey::from_event(&f.base.event.event_id),
        received_at: std::time::Instant::now(),
        trace: tracing::Span::none(),
        timing: None,
    };
    let OrdinaryPlan::Routed(plan) = routing_plan::plan(
        &request,
        &keys,
        now,
        RoutingOptions {
            enabled: true,
            attributes_signed: true,
            non_human_providers: &Default::default(),
        },
    )
    .unwrap() else {
        panic!("durable plan required")
    };
    let candidate =
        Candidate::prepare(&request, &plan, b"verified fixture body", &keys, now).unwrap();
    f.base.server.store().admit(&candidate).await.unwrap();
    f.base.event = plan
        .targets
        .iter()
        .find(|t| t.consumer.is_default())
        .unwrap()
        .event
        .clone();
    let receipt = f
        .forms
        .prepare(&f.base.channel, &f.base.event, &message(), "key")
        .await
        .unwrap();
    assert!(matches!(
        receipt.state,
        FormPreparationState::Pending { .. }
    ));
    assert_eq!(
        f.forms
            .prepare(&f.base.channel, &f.base.event, &message(), "key")
            .await
            .unwrap()
            .preparation_id,
        receipt.preparation_id
    );
    assert_eq!(
        f.forms
            .prepare(&f.base.channel, &f.base.event, &message(), "other")
            .await
            .unwrap_err(),
        Error::Conflict
    );
    let named = plan
        .targets
        .iter()
        .find(|t| !t.consumer.is_default())
        .unwrap()
        .event
        .clone();
    let other = f
        .forms
        .prepare(&f.base.channel, &named, &message(), "key")
        .await
        .unwrap();
    assert_ne!(other.preparation_id, receipt.preparation_id);
    assert_eq!(f.graph.calls.load(Ordering::SeqCst), 0);
}
