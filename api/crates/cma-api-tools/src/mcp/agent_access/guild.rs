use super::*;
use layer2_core::{
    guild_shares::work::{GuildQuestionCaller, GuildQuestionError as Error},
    sandbox::agent_access_tool::AgentAccessRequester,
};

pub(super) const NAME: &str = "guild_ask";

pub(super) fn tool() -> Value {
    json!({
        "name":NAME, "title":"Ask the Guild ticket originator",
        "description":"Only during a Guild task. Combine clarifications into one question visible on that ticket. Never include private conversation or credentials. End the turn after asking. CMA waits for the answer. Repeat only the identical call if delivery is uncertain.",
        "inputSchema":{"type":"object","additionalProperties":false,
            "required":["turn","question"],
            "properties":{
                "turn":{"type":"string","description":"Copy the turn reference above the line in the current Guild task."},
                "question":{"type":"string","minLength":1,"maxLength":4096,"description":"One ticket question, at most 4096 UTF-8 bytes."}
            }},
        "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":true}
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    turn: String,
    question: String,
}

pub(super) async fn invoke(
    state: &AccessState,
    requester: AgentAccessRequester,
    id: Value,
    arguments: Value,
) -> Response {
    let Ok(args) = serde_json::from_value::<Arguments>(arguments) else {
        return rpc_error(id, -32602, "Invalid guild_ask arguments");
    };
    let caller = GuildQuestionCaller {
        agent_id: requester.agent_id,
        owner: requester.owner,
        sandbox_id: requester.sandbox_id,
        conversation: requester.conversation,
    };
    let outcome = match &state.questions {
        Some(service) => {
            service
                .ask_question(&caller, &args.turn, &args.question)
                .await
        }
        None => Err(Error::OutsideTurn),
    };
    let (status, message) = match outcome {
        Ok(()) => (
            "posted",
            "Question posted. End this turn now. CMA will wait for the answer.",
        ),
        Err(Error::OutsideTurn) => (
            "guild_turn_required",
            "guild_ask requires the current Guild task turn.",
        ),
        Err(Error::GrantEnded) => (
            "guild_grant_ended",
            "Permission to ask has ended. Stop work.",
        ),
        Err(Error::Invalid) => (
            "guild_question_invalid",
            "Provide one nonempty question of at most 4096 UTF-8 bytes.",
        ),
        Err(Error::Conflict) => (
            "guild_question_conflict",
            "This turn already requested a different question. End the turn.",
        ),
        Err(Error::AccessOpen) => (
            "guild_access_pending",
            "Not sent: your access request for this task has no answer yet. End this turn. CMA keeps \
             the ticket waiting and gives you the task again after the decision. Ask then if you \
             still need to.",
        ),
        Err(Error::Lost) => (
            "guild_run_lost",
            "This run no longer holds the ticket. Stop work.",
        ),
        Err(Error::Limit) => (
            "guild_question_limit",
            "Guild refused the question at its limit. End the turn.",
        ),
        Err(Error::Refused) => (
            "guild_question_refused",
            "The question could not be posted. End the turn.",
        ),
        Err(Error::Screen) => (
            "guild_question_withheld",
            "The question could not be screened. End the turn.",
        ),
        Err(Error::Pending) => (
            "guild_question_pending",
            "Delivery is unconfirmed. End this turn and let CMA check it.",
        ),
        Err(Error::Unavailable) => (
            "guild_question_unavailable",
            "Delivery is unknown. Retry only the identical call.",
        ),
    };
    result(
        id,
        json!({"isError":outcome.is_err(),"structuredContent":{"status":status},
        "content":[{"type":"text","text":message}]}),
    )
}
