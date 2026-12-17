use metrics_exporter_prometheus::PrometheusHandle;
use std::{collections::BTreeMap, time::Duration};

pub fn sample(scrape: &str, name: &str, labels: &[(&str, &str)]) -> f64 {
    let expected: BTreeMap<_, _> = labels.iter().copied().collect();
    scrape
        .lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| {
            let (key, value) = line.split_once(' ')?;
            let (metric, actual) = match key.split_once('{') {
                Some((metric, labels)) => (
                    metric,
                    labels
                        .trim_end_matches('}')
                        .split(',')
                        .filter_map(|label| label.split_once('='))
                        .map(|(k, v)| (k, v.trim_matches('"')))
                        .collect(),
                ),
                None => (key, BTreeMap::new()),
            };
            (metric == name && actual == expected).then(|| value.parse::<f64>().unwrap())
        })
        .unwrap_or(0.)
}

pub async fn finalized(metrics: &PrometheusHandle, completed: f64) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let scrape = metrics.render();
            if sample(
                &scrape,
                "cmaeg_turn_duration_seconds_count",
                &[("provider", "cma_codex"), ("outcome", "completed")],
            ) >= completed
                && sample(&scrape, "cmaeg_turns_inflight", &[]) == 0.
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("routed invocation must finish its observation guard");
}

pub async fn wait_for_sample(
    metrics: &PrometheusHandle,
    name: &str,
    labels: &[(&str, &str)],
    value: f64,
) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if sample(&metrics.render(), name, labels) >= value {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("expected a positive routed metric observation");
}

pub async fn media_scenarios(metrics: &PrometheusHandle) {
    use crate::preparation_support::{voice, Media, Speech};
    use cmaeg::{
        ingress::launch::{LaunchOutcome, TurnLauncher},
        telemetry::timing::{IngressTiming, MediaLabel},
    };
    let completed = || {
        sample(
            &metrics.render(),
            "cmaeg_turn_duration_seconds_count",
            &[("provider", "cma_codex"), ("outcome", "completed")],
        )
    };
    let baseline = metrics.render();
    let expected = completed() + 1.;
    let mut media = Media::new(Speech::Words, Duration::from_secs(2)).await;
    let mut request = media.turn("prepared-cohort", vec![voice(&media, 0, Some(4))], |_| {});
    let timing = IngressTiming::new("custom");
    timing.received();
    request.timing = Some(timing.clone());
    media.input(request).await;
    media.fixture.terminal().await;
    finalized(metrics, expected).await;
    assert_eq!(timing.media(), MediaLabel::Prepared);
    let labels = [
        ("source", "custom"),
        ("cold", "false"),
        ("media", "prepared"),
    ];
    assert_eq!(
        sample(
            &metrics.render(),
            "cmaeg_ingress_to_provider_seconds_count",
            &labels
        ) - sample(
            &baseline,
            "cmaeg_ingress_to_provider_seconds_count",
            &labels
        ),
        1.
    );
    media.fixture.fake.close().await;

    let gate = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let mut fixture = super::ready_fixture_with(crate::fake_provider::FakeProviderConfig {
        attachment_gate: Some(gate.clone()),
        ..Default::default()
    })
    .await;
    std::sync::Arc::make_mut(&mut fixture.channel)
        .definition
        .partition
        .key = cmaeg_core::channel::PartitionKey::Conversation;
    *fixture.recovery_channel.0.lock().unwrap() = Some(fixture.channel.clone());
    let expected = completed() + 2.;
    let baseline = metrics.render();
    let photo = serde_json::from_value(serde_json::json!({
        "type":"message","text":"media fixture","attachments":[{"reference":"synthetic-photo","kind":"image","filename":"photo.png","mime_type":"image/png"}],"mentions_bot":false
    })).unwrap();
    let first = fixture.request_with_kind("fence-predecessor", Some(photo));
    let mut second = fixture.request("fence-successor");
    assert_eq!(first.conversation_id, second.conversation_id);
    let timing = IngressTiming::new("custom");
    timing.received();
    second.timing = Some(timing.clone());
    assert!(matches!(
        fixture.runner.launch(first).await,
        LaunchOutcome::Admitted { .. }
    ));
    fixture.wait_for_posts(1).await;
    assert!(matches!(
        fixture.runner.launch(second).await,
        LaunchOutcome::Admitted { .. }
    ));
    tokio::time::timeout(Duration::from_secs(2), async {
        while timing.media() != MediaLabel::Fenced {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("successor entered the real local predecessor fence");
    assert_eq!(
        fixture
            .fake
            .requests()
            .iter()
            .filter(|r| r.method == "POST")
            .count(),
        1
    );
    gate.add_permits(1);
    fixture.wait_for_posts(2).await;
    fixture.terminal().await;
    finalized(metrics, expected).await;
    let measured = metrics.render();
    assert_eq!(
        sample(&measured, "cmaeg_media_fence_wait_seconds_count", &[])
            - sample(&baseline, "cmaeg_media_fence_wait_seconds_count", &[]),
        1.
    );
    let labels = [("source", "custom"), ("cold", "false"), ("media", "fenced")];
    assert_eq!(
        sample(
            &measured,
            "cmaeg_ingress_to_provider_seconds_count",
            &labels
        ) - sample(
            &baseline,
            "cmaeg_ingress_to_provider_seconds_count",
            &labels
        ),
        1.
    );
    fixture.fake.close().await;
}

pub async fn failure_scenario(metrics: &PrometheusHandle) {
    use cmaeg::ingress::launch::{LaunchOutcome, TurnLauncher};
    let mut fixture = super::ready_fixture_with(crate::fake_provider::FakeProviderConfig {
        response_refusal: Some((400, "invalid_json".into())),
        ..Default::default()
    })
    .await;
    let baseline = metrics.render();
    let labels = [("provider", "cma_codex"), ("outcome", "provider_rejected")];
    let before = sample(&baseline, "cmaeg_turn_duration_seconds_count", &labels);
    assert!(matches!(
        fixture
            .runner
            .launch(fixture.request("refusal-metric"))
            .await,
        LaunchOutcome::Admitted { .. }
    ));
    assert_eq!(
        fixture.terminal().await.states[0]["phase"]["state"],
        "refused"
    );
    wait_for_sample(
        metrics,
        "cmaeg_turn_duration_seconds_count",
        &labels,
        before + 1.,
    )
    .await;
    let labels = [("provider", "cma_codex"), ("kind", "provider_rejected")];
    assert_eq!(
        sample(&metrics.render(), "cmaeg_provider_errors_total", &labels)
            - sample(&baseline, "cmaeg_provider_errors_total", &labels),
        1.
    );
    fixture.fake.close().await;
}
