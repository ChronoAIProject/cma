use std::sync::Arc;

use axum::{
    http::{Method, StatusCode},
    Extension, Router,
};
use cma_conversation_service::agent_command_service::AgentCommandService;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, CommandLedgerError, CommandReservation, CommandReservationResult,
            MAX_COMMAND_REVIEW_PAGE,
        },
        store::{AgentStore, Page},
        AgentReadService,
    },
    AgentId, Authorization, RuntimeCapabilities, RuntimeCapability, SubjectId,
};

use super::Scenario;
use crate::{
    conversation::command_test_support::Authority,
    responses::v2::{
        controls::fixtures::{
            call, context, fixture, fixture_with_receipt, send_now_fixture, Fixture, SOURCE,
        },
        ResponsesV2State,
    },
};

pub(super) async fn scenario(name: &str) -> Option<Scenario> {
    let send_now = name.strip_prefix("send_now_v2_");
    let mode = send_now.or_else(|| name.strip_prefix("response_controls_v2_"))?;
    let receipt = mode.strip_prefix("receipt_");
    let review = mode.strip_prefix("review_");
    let mode = receipt.or(review).unwrap_or(mode);
    assert!([
        "owner",
        "foreign",
        "anonymous",
        "owner_without_access",
        "unsupported",
        "unavailable",
        "queued",
        "stale"
    ]
    .contains(&mode));
    let f = if send_now.is_some() {
        send_now_fixture().await
    } else if receipt.is_some() {
        fixture_with_receipt().await
    } else {
        fixture(mode != "queued").await
    };
    if mode == "owner" && receipt.is_none() && review.is_none() {
        crate::responses::v2::controls::fixtures::pending_approval(&f, "approval-contract").await;
    }
    if mode == "unsupported" || mode == "stale" {
        let mut agent = f
            .store
            .get_agent(&AgentId("agt_fixture".into()))
            .await
            .unwrap()
            .unwrap();
        let previous = agent.revision;
        if mode == "unsupported" {
            agent.capabilities = RuntimeCapabilities::new([RuntimeCapability::Conversation]);
        }
        agent.revision += 1;
        f.store.save_agent(previous, agent).await.unwrap();
    }
    let subject = if mode == "foreign" {
        "foreign"
    } else {
        "owner-a"
    };
    let mut caller = context(subject);
    if mode == "owner_without_access" {
        caller.caller.authorization = Authorization::none();
    }
    let router = if review.is_some() {
        review_router(f, mode == "unavailable").await
    } else {
        f.router
    };
    Some(Scenario {
        router: router.layer(Extension(caller.clone())).layer(Extension(
            crate::DelegatedCredential::new("fixture-credential".into()),
        )),
        subject: (mode != "anonymous").then_some(subject),
        authorization: caller.caller.authorization,
        symbols: Default::default(),
    })
}

// The public client only sends valid cursors and does not expose the limit.
// Exercise the raw HTTP query contract through the same router as the corpus.
pub(super) async fn verify_raw_command_review_queries() -> (&'static str, &'static str) {
    const PATH: &str = "/api/v2/agents/agt_fixture/command-reviews";
    const CODE: &str = "invalid_command_review_page";
    let router = review_router(fixture(true).await, false).await;
    for limit in 1..=MAX_COMMAND_REVIEW_PAGE {
        let path = format!("{PATH}?limit={limit}");
        let (status, page) = call(&router, Method::GET, &path, "owner-a", None, None).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert_eq!(page["data"][0]["command_id"], SOURCE, "{path}");
        assert_eq!(page["data"].as_array().unwrap().len(), 1, "{path}");
        assert!(page["next_after"].is_null(), "{path}");
    }
    for query in ["limit=0", "limit=5", "limit=invalid", "after=invalid"] {
        let path = format!("{PATH}?{query}");
        let (status, problem) = call(&router, Method::GET, &path, "owner-a", None, None).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}");
        assert_eq!(
            problem,
            serde_json::json!({
                "error": {
                    "type": "invalid_request_error",
                    "code": CODE,
                    "message": "Supply a positive decimal cursor and a page limit from 1 to 4.",
                    "param": "query"
                }
            }),
            "{path}"
        );
    }
    ("GET /api/v2/agents/{agent_id}/command-reviews", CODE)
}

async fn review_router(f: Fixture, unavailable: bool) -> Router {
    let parked = f
        .store
        .get_command(&AgentCommandId(SOURCE.into()))
        .await
        .unwrap()
        .unwrap();
    let page = if unavailable {
        Err(CommandLedgerError::Unavailable)
    } else {
        Ok(parked)
    };
    let commands =
        AgentCommandService::new(Arc::new(ReviewPage(page)), f.access, Arc::new(Authority));
    let reads = AgentReadService::new(f.store, Arc::new(super::super::agents_tests::TestResources));
    crate::responses::v2::router(ResponsesV2State::new(
        crate::agent_page::AgentPageOrigin::test(),
        commands,
        reads,
    ))
}

// The production ledger selects parked commands. The public replay tests
// supply that selected record to the real authorization and projection path.
struct ReviewPage(Result<AdmittedAgentCommand, CommandLedgerError>);

#[async_trait::async_trait]
impl AgentCommandStore for ReviewPage {
    async fn command_review_page(
        &self,
        agent: &AgentId,
        owner: &SubjectId,
        after: u64,
        limit: usize,
    ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
        let parked = self.0.as_ref().map_err(Clone::clone)?;
        assert_eq!(agent, &parked.receipt.envelope.agent_id);
        assert_eq!(owner.as_str(), "owner-a");
        assert!((1..=MAX_COMMAND_REVIEW_PAGE).contains(&limit));
        Ok(Page {
            items: (after < parked.receipt.agent_order)
                .then(|| parked.clone())
                .into_iter()
                .take(limit)
                .collect(),
            next: None,
        })
    }

    async fn reserve_command(
        &self,
        _: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        unreachable!("listing reviews never reserves a command")
    }

    async fn get_command(
        &self,
        _: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        unreachable!("listing reviews reads one page")
    }

    async fn get_response_command(
        &self,
        _: &AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        unreachable!("listing reviews reads one page")
    }
}
