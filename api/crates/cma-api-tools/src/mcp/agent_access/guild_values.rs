use super::*;
use layer2_core::{
    guild_shares::work::{
        GuildQuestionCaller, GuildValueFault as Fault, GuildValuesError as Error, MAX_VALUES_BYTES,
        MAX_VALUE_CHARS, MAX_VALUE_DEPTH,
    },
    sandbox::agent_access_tool::AgentAccessRequester,
};

pub(super) const NAME: &str = "guild_values";
/// The most names said back of those a task does not ask for, and the
/// most of each. They are the caller's own, and are quoted.
const UNASKED_SHOWN: usize = 10;
const UNASKED_CHARS: usize = 64;

const STANDS: &str = " The set recorded earlier in this turn still stands.";
const NO_MORE: &str = " No further values are taken in this turn. Say in your final reply what \
is missing.";

pub(super) fn tool() -> Value {
    json!({
        "name":NAME, "title":"Give the values a Guild task asks for",
        "description":"Only during a Guild task that lists values. Before your final reply, give every value you know in one call, under the names the task lists. Never make a value up, and never include private conversation or credentials. Leave out a value you do not know. If the call is refused, correct what it names and call once more with the full set.",
        "inputSchema":{"type":"object","additionalProperties":false,
            "required":["turn","values"],
            "properties":{
                "turn":{"type":"string","description":"Copy the turn reference above the line in the current Guild task."},
                "values":{"type":"object","description":"The values by name: a number for a number, a string for a text, true or false for a yes or no, and one of the listed texts for a choice."}
            }},
        "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":true}
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Arguments {
    turn: String,
    values: serde_json::Map<String, Value>,
}

/// What is wrong with one value, by the task's name for it. Nothing of
/// what was given is said back.
fn fault(fault: &Fault) -> String {
    match fault {
        Fault::Required(name) => format!("`{name}` is required and was not given."),
        Fault::Number(name) => format!("`{name}` must be a JSON number."),
        Fault::Text(name) => format!("`{name}` must be a JSON string."),
        Fault::Boolean(name) => format!("`{name}` must be true or false."),
        Fault::Choice(name) => {
            format!("`{name}` must be exactly one of the choices the task lists.")
        }
        Fault::Long { name, over } => format!(
            "`{name}` is {over} characters longer than the {MAX_VALUE_CHARS} a value may be."
        ),
        Fault::Deep(name) => {
            format!("`{name}` is nested more than {MAX_VALUE_DEPTH} levels deep.")
        }
        Fault::Credential(name) => {
            format!("`{name}` contains what looks like a credential. Remove it.")
        }
        Fault::Large { over } => format!(
            "All values together are {over} bytes more than the {MAX_VALUES_BYTES} a result holds."
        ),
    }
}

/// The names the task does not ask for, as a sentence. Empty for none.
fn unasked(names: &[String]) -> String {
    if names.is_empty() {
        return String::new();
    }
    let quoted = names.iter().take(UNASKED_SHOWN).map(|name| {
        let name: String = name.chars().take(UNASKED_CHARS).collect();
        Value::String(name).to_string()
    });
    let quoted = quoted.collect::<Vec<_>>().join(", ");
    let more = match names.len().saturating_sub(UNASKED_SHOWN) {
        0 => String::new(),
        more => format!(", and {more} more"),
    };
    format!(" Not sent, because the task does not ask for them: {quoted}{more}.")
}

pub(super) async fn invoke(
    state: &AccessState,
    requester: AgentAccessRequester,
    id: Value,
    arguments: Value,
) -> Response {
    let Ok(args) = serde_json::from_value::<Arguments>(arguments) else {
        return rpc_error(id, -32602, "Invalid guild_values arguments");
    };
    let caller = GuildQuestionCaller {
        agent_id: requester.agent_id,
        owner: requester.owner,
        sandbox_id: requester.sandbox_id,
        conversation: requester.conversation,
    };
    let outcome = match &state.values {
        Some(service) => service.give_values(&caller, &args.turn, &args.values).await,
        None => Err(Error::OutsideTurn),
    };
    let stands = |stands: &bool| if *stands { STANDS } else { "" };
    let (status, message) = match &outcome {
        Ok(taken) => (
            "recorded",
            format!(
                "Values recorded. Write your final reply now. To change them, call \
                 guild_values again with the full set.{}",
                unasked(&taken.unasked)
            ),
        ),
        Err(Error::OutsideTurn) => (
            "guild_turn_required",
            "guild_values requires the current Guild task turn.".to_owned(),
        ),
        Err(Error::GrantEnded) => (
            "guild_grant_ended",
            "Permission to work on this ticket has ended. Stop work.".to_owned(),
        ),
        Err(Error::Asked) => (
            "guild_values_after_question",
            "This turn already asked a question, so no values are taken in it. End the turn, \
             and give the values in the turn that follows the answer."
                .to_owned(),
        ),
        Err(Error::NotWanted) => (
            "guild_values_not_wanted",
            "This task asks for no values. Nothing was recorded.".to_owned(),
        ),
        Err(Error::Closed) => (
            "guild_values_closed",
            format!(
                "Nothing was recorded.{NO_MORE} A set recorded earlier in this turn, if any, \
                 still stands."
            ),
        ),
        Err(Error::Unfit {
            faults,
            last,
            stands: earlier,
        }) => {
            let faults = faults.iter().map(fault).collect::<Vec<_>>().join(" ");
            let next = match last {
                true => NO_MORE,
                false => {
                    " Correct this and call guild_values once more with the full set. After \
                     one more set that does not fit, no further values are taken in this turn."
                }
            };
            (
                "guild_values_unfit",
                format!(
                    "This set was not recorded. {faults}{next}{}",
                    stands(earlier)
                ),
            )
        }
        Err(Error::Screen { stands: earlier }) => (
            "guild_values_withheld",
            format!(
                "This set could not be checked for credentials and was not recorded. You may \
                 repeat the identical call.{}",
                stands(earlier)
            ),
        ),
        Err(Error::Lost) => (
            "guild_run_lost",
            "This run no longer holds the ticket. Stop work.".to_owned(),
        ),
        Err(Error::Unavailable) => (
            "guild_values_unavailable",
            "The values this task asks for could not be read just now, and nothing was \
             recorded. Repeat the identical call."
                .to_owned(),
        ),
    };
    result(
        id,
        json!({"isError":outcome.is_err(),"structuredContent":{"status":status},
        "content":[{"type":"text","text":message}]}),
    )
}
