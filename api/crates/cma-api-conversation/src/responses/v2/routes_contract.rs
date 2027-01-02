use super::*;
use std::collections::BTreeMap;

#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub(in super::super) struct CreateV2ResponseRequest {
    conversation: Option<Value>,
    input: Value,
    stream: bool,
    model: Option<String>,
    metadata: Option<BTreeMap<String, String>>,
    event_context: Option<super::super::event_context::EventContext>,
    /// Admit only while this terminal Turn is still the latest, with no intervening input.
    #[schema(minimum = 1, maximum = 9223372036854775807_u64)]
    after_turn_sequence: Option<u64>,
    answer_context: Option<crate::conversation::AnswerContextRequest>,
    task_acceptance: Option<crate::rest::task_acceptance_shapes::TaskAcceptanceRequestView>,
    /// Exact provider binding generation; valid only with a binding credential.
    #[schema(minimum = 1)]
    binding_generation: Option<u64>,
    store: Option<bool>,
}

#[utoipa::path(get, path = "/api/v2", tag = "responses v2", responses((status = 200, body = Value)))]
pub(in super::super) async fn capabilities(auth: Auth) -> Response {
    if auth.is_err() {
        return error::unauthenticated();
    }
    Json(serde_json::json!({
        "object":"cma.responses.capabilities", "version":2,
        "create":"/api/v2/responses", "agent_alias":"/api/v2/agents/{agent_id}/responses",
        "retrieve":"/api/v2/responses/{response_id}", "conversation":"/api/v2/conversations/{conversation_id}",
        "items":"/api/v2/conversations/{conversation_id}/items",
        "controls":{"path":"/api/v2/agents/{agent_id}/responses/{response_id}/controls",
            "observe":"GET","submit":"POST","commands":["cancel","steer","resolve_approval"],
            "idempotency_header":"Idempotency-Key","idempotency_required":true,
            "target":"bound_response_turn","completion":"command_delivery"},
        "retained_output":"/api/v2/responses/{response_id}/retained-output",
        "command_status":"/api/v2/commands/{command_id}",
        "queued_cancellation":{"path":"/api/v2/agents/{agent_id}/responses/{response_id}/queued-cancellation",
            "observe":"GET","submit":"POST","idempotency_header":"Idempotency-Key","idempotency_required":true,
            "target":"unbound_response_command","completion":"source_cancelled"},
        "replay":{"path":"/api/v2/responses/{response_id}/events","cursor":"starting_after","header":"Last-Event-ID","durable":true},
        "creation":{"stream":true,"conversation":"existing_agent","previous_response_id":false,"store":true,"input":"user_text","model":"current_agent_settings","idempotency_header":"Idempotency-Key"},
        "output":{"standard_items":["message","mcp_call"],"text_deltas":"durable_message_commits","tools":"activity_only"},
        "companion":"/api/v1/agui/events?thread_id={agent_id}",
        "documentation":"https://github.com/ChronoAIProject/cma#public-interfaces"
    })).into_response()
}
