use super::*;
use crate::request_rules::{question_port, question_reply, QuestionOutcome};
use layer2_core::{
    guild_shares::work::{GuildQuestionCaller, GuildQuestionError as Error},
    sandbox::agent_access_tool::AgentAccessRequester,
};

pub(super) const NAME: &str = "guild_ask";

// formal: no decision — Render the fixed Guild question schema.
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

// formal: core — Serde decodes the arguments and the Guild trait receives the original caller. question_port and question_reply select the effect and the fixed public response. | request_rules::question_reply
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
    let outcome = match question_port(state.questions.as_ref()) {
        Err(outcome) => outcome,
        Ok(service) => match service
            .ask_question(&caller, &args.turn, &args.question)
            .await
        {
            Ok(()) => QuestionOutcome::Posted,
            Err(Error::OutsideTurn) => QuestionOutcome::OutsideTurn,
            Err(Error::GrantEnded) => QuestionOutcome::GrantEnded,
            Err(Error::Invalid) => QuestionOutcome::Invalid,
            Err(Error::Conflict) => QuestionOutcome::Conflict,
            Err(Error::Lost) => QuestionOutcome::Lost,
            Err(Error::Limit) => QuestionOutcome::Limit,
            Err(Error::Refused) => QuestionOutcome::Refused,
            Err(Error::Screen) => QuestionOutcome::Screen,
            Err(Error::Pending) => QuestionOutcome::Pending,
            Err(Error::Unavailable) => QuestionOutcome::Unavailable,
        },
    };
    let reply = question_reply(outcome);
    result(
        id,
        json!({"isError":reply.is_error,"structuredContent":{"status":reply.status},
        "content":[{"type":"text","text":reply.guidance}]}),
    )
}
