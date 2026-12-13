use super::*;
use layer2_core::account_deletion::{AccountDeletionError, AccountStanding};
use std::sync::OnceLock;

#[derive(Default)]
struct StandingAfterAdmission {
    store: OnceLock<Arc<InMemorySandboxStore>>,
    deleting: bool,
}

#[async_trait]
impl AccountStanding for StandingAfterAdmission {
    async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
        let agent = AgentId("agt_fixture".into());
        if self
            .store
            .get()
            .unwrap()
            .list_queued_inputs(&agent)
            .await
            .unwrap()
            .is_empty()
        {
            return Ok(false);
        }
        if self.deleting {
            Ok(true)
        } else {
            Err(AccountDeletionError::Unavailable)
        }
    }
}

#[tokio::test]
async fn fresh_send_reports_its_ids_during_a_standing_outage_and_conceals_them_on_deletion() {
    for path in ["/api/v2/responses", "/api/v2/agents/agt_fixture/responses"] {
        for deleting in [false, true] {
            let standing = Arc::new(StandingAfterAdmission {
                deleting,
                ..Default::default()
            });
            let f = fixture_with_standing(standing.clone()).await;
            assert!(standing.store.set(f.store.clone()).is_ok());
            let post = || {
                request(
                    Method::POST,
                    path,
                    "owner-a",
                    None,
                    Some(json!({
                        "conversation":"agt_fixture", "input":"private input", "stream":true
                    })),
                )
            };
            let first = f.router.clone().oneshot(post()).await.unwrap();
            let rows = f
                .store
                .list_queued_inputs(&AgentId("agt_fixture".into()))
                .await
                .unwrap();
            assert_eq!(rows.len(), 1);
            if deleting {
                assert_eq!(first.status(), StatusCode::SERVICE_UNAVAILABLE);
                assert!(!first.headers().contains_key("x-cma-command-id"));
                assert!(!first.headers().contains_key("x-cma-response-id"));
            } else {
                let receipt = &rows[0].receipt;
                assert_eq!(first.status(), StatusCode::OK);
                assert_eq!(
                    first.headers()["x-cma-command-id"],
                    receipt.envelope.command_id.as_str()
                );
                assert_eq!(
                    first.headers()["x-cma-response-id"],
                    receipt.response_id.as_ref().unwrap().as_str()
                );
                let bytes = axum::body::to_bytes(first.into_body(), 2048).await.unwrap();
                let frame = std::str::from_utf8(&bytes).unwrap();
                assert_eq!(
                    frame
                        .lines()
                        .filter(|line| line.starts_with("event:"))
                        .collect::<Vec<_>>(),
                    ["event: error"]
                );
                assert!(frame.contains("response_observation_unavailable"));
                assert!(!frame.lines().any(|line| line.starts_with("id:")));
                assert!(!frame.contains("private input"));
            }
        }
    }
}
