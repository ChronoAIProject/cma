use super::*;

#[tokio::test(start_paused = true)]
async fn live_release_checks_each_account_once_per_frame() {
    use crate::observation_test_support::{attach, custody};
    use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
    use cma_conversation_service::agent_observation::observation_scope;

    #[derive(Default)]
    struct Reads(std::sync::Mutex<Vec<String>>);
    #[async_trait::async_trait]
    impl AccountStanding for Reads {
        async fn erasing(&self, subject: &SubjectId) -> Result<bool, AccountDeletionError> {
            self.0.lock().unwrap().push(subject.to_string());
            Ok(false)
        }
    }

    for observed in [false, true] {
        for subject in ["owner-a", "reader"] {
            let mut f = fixture(true, true).await;
            share(&f).await;
            let standing = Arc::new(Reads::default());
            let access = f
                .access
                .as_ref()
                .clone()
                .with_account_standing(standing.clone());
            f.state.reads = f.state.reads.with_resource_access(Arc::new(access));
            let agent = f
                .store
                .get_agent(&AgentId("agt_fixture".into()))
                .await
                .unwrap()
                .unwrap();
            if observed {
                (f.state.reads, _) = attach(&f.state.reads, f.store.clone());
            }
            let auth = AuthenticatedResourceCaller {
                context: context(subject),
                credential: Some(crate::DelegatedCredential::new("fixture-credential".into())),
            };
            let mut open = observation_scope(
                custody(&agent),
                open(
                    f.state.with_event_wake(true, Duration::from_secs(1)),
                    auth,
                    agent.id.clone(),
                    Some("follow=true".into()),
                    HeaderMap::new(),
                ),
            )
            .await
            .unwrap();
            assert_eq!(open.observation.is_some(), observed);
            let frame = Frame {
                event: Event::default().event("cma.agent.live").data("{}"),
                live: true,
                fragment: Some(fragment(&open).into()),
                terminal: None,
            };
            open.live_batch_needs_validation = true;
            for _ in 0..2 {
                standing.0.lock().unwrap().clear();
                assert!(open.release(&frame).await);
                let mut reads = standing.0.lock().unwrap().clone();
                reads.sort();
                let expected = if subject == "reader" {
                    vec!["owner-a", "reader"]
                } else {
                    vec!["owner-a"]
                };
                assert_eq!(reads, expected, "observed={observed}, caller={subject}");
            }
        }
    }
}

#[tokio::test]
async fn agent_v2_buffered_frames_recheck_deleting_recipient_and_owner() {
    use crate::rest::shared_stream_tests::ChangingStanding;
    for deleting in ["reader", "owner-a", "unrelated", "outage"] {
        let mut f = fixture(true, true).await;
        share(&f).await;
        let standing = Arc::new(ChangingStanding::default());
        let access = Arc::new(
            f.access
                .as_ref()
                .clone()
                .with_account_standing(standing.clone()),
        );
        f.state.reads = f.state.reads.with_resource_access(access);
        let router = crate::agent_v2::router(f.state);
        let response = router
            .oneshot(request(
                Method::GET,
                &format!("{EVENTS}?follow=false"),
                "reader",
                None,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body().into_data_stream();
        assert!(body.next().await.unwrap().is_ok());
        *standing.0.lock().unwrap() = Some(deleting);
        let next = body.next().await;
        if deleting == "unrelated" {
            assert!(next.unwrap().is_ok());
        } else {
            assert!(next.is_none(), "a buffered frame escaped after {deleting}");
        }
    }
}

#[tokio::test]
async fn agent_v2_live_batch_rechecks_standing_between_frames() {
    use crate::rest::shared_stream_tests::ChangingStanding;
    for deleting in ["reader", "owner-a", "unrelated", "outage"] {
        let mut f = fixture(true, true).await;
        share(&f).await;
        let standing = Arc::new(ChangingStanding::default());
        let access = Arc::new(
            f.access
                .as_ref()
                .clone()
                .with_account_standing(standing.clone()),
        );
        f.state.reads = f.state.reads.with_resource_access(access);
        let auth = AuthenticatedResourceCaller {
            context: context("reader"),
            credential: Some(crate::DelegatedCredential::new("fixture-credential".into())),
        };
        let mut open = open(
            f.state,
            auth,
            AgentId("agt_fixture".into()),
            None,
            HeaderMap::new(),
        )
        .await
        .unwrap();
        open.pending.clear();
        let source = fragment(&open);
        let frame = Frame {
            event: Event::default().event("cma.agent.live").data("{}"),
            live: true,
            fragment: Some(source.into()),
            terminal: None,
        };
        open.live_batch_needs_validation = true;
        assert!(open.release(&frame).await);
        *standing.0.lock().unwrap() = Some(deleting);
        assert_eq!(open.release(&frame).await, deleting == "unrelated");
    }
}

#[tokio::test(start_paused = true)]
async fn agent_v2_live_revocation_closes_without_waiting_for_fallback() {
    use crate::rest::shared_stream_tests::ChangingStanding;
    for event_wake in [false, true] {
        for deleting in ["reader", "owner-a", "unrelated", "outage"] {
            let mut f = fixture(true, true).await;
            share(&f).await;
            let standing = Arc::new(ChangingStanding::default());
            let access = Arc::new(
                f.access
                    .as_ref()
                    .clone()
                    .with_account_standing(standing.clone()),
            );
            f.state.reads = f.state.reads.with_resource_access(access);
            let auth = AuthenticatedResourceCaller {
                context: context("reader"),
                credential: Some(crate::DelegatedCredential::new("fixture-credential".into())),
            };
            let mut open = open(
                f.state.with_event_wake(event_wake, Duration::from_secs(1)),
                auth,
                AgentId("agt_fixture".into()),
                None,
                HeaderMap::new(),
            )
            .await
            .unwrap();
            open.pending.clear();
            open.initial_gap = false;
            let frame = Frame {
                event: Event::default().event("cma.agent.live").data("{}"),
                live: true,
                fragment: Some(fragment(&open).into()),
                terminal: None,
            };
            open.pending.extend([frame.clone(), frame]);
            open.live_batch_needs_validation = true;
            let mut body = response(open).into_body().into_data_stream();
            assert!(body.next().await.unwrap().is_ok());
            *standing.0.lock().unwrap() = Some(deleting);
            let start = tokio::time::Instant::now();
            let next = body.next().await;
            if deleting == "unrelated" {
                assert!(next.unwrap().is_ok());
            } else {
                assert!(next.is_none(), "a live frame escaped after {deleting}");
            }
            assert_eq!(
                start.elapsed(),
                Duration::ZERO,
                "event_wake={event_wake}, standing={deleting}"
            );
        }
    }
}
