use std::time::{Duration, Instant};

use serde_json::Value;

use crate::model::{now, Intent, Reason};

use super::{
    bind, check_answer, digest, http, set_header_identity, sse::Stream, submitted, Outcome,
    Protocol,
};

struct Run {
    id: String,
    answer: String,
    complete: bool,
}

impl Protocol {
    pub(super) async fn agui_send(
        &self,
        intent: &Intent,
        outcome: &mut Outcome,
    ) -> Result<(), Reason> {
        let response = self.post_cma(intent, "/api/v1/agui/run", true).await?;
        submitted(&response, outcome)?;
        set_header_identity(response.headers(), outcome);
        if outcome.evidence.command.is_none() {
            return Err(Reason::Contract);
        }
        let run = parse(Stream::open(response)?, &intent.target, None).await?;
        bind(&mut outcome.evidence.conversation, &run.id)?;
        outcome.evidence.delivery_at = Some(now());
        if !run.complete {
            return Err(Reason::TerminalFailed);
        }
        outcome.evidence.result_digest = Some(check_answer(&run.answer, intent)?);
        Ok(())
    }

    pub(super) async fn agui_verify(
        &self,
        intent: &Intent,
        outcome: &mut Outcome,
    ) -> Result<(), Reason> {
        let response = self
            .post_cma(intent, "/api/v1/agui/run/receipt", false)
            .await?;
        let receipt = http::json(response).await?;
        if receipt.is_null() {
            return Err(Reason::ReceiptMissing);
        }
        http::same(&receipt["threadId"], &intent.target)?;
        outcome.evidence.receipt_at.get_or_insert_with(now);
        let run_id = http::id(&receipt["runId"]).map_err(|_| Reason::TerminalMissing)?;
        bind(&mut outcome.evidence.conversation, run_id)?;
        if let Some(command) = &outcome.evidence.command {
            let found = self
                .response_json(&format!("/api/v2/commands/{command}"))
                .await?;
            http::same(&found["object"], "cma.agent.command")?;
            http::same(&found["receipt"]["command_id"], command)?;
            http::same(&found["receipt"]["agent_id"], &intent.target)?;
            if found["turn_sequence"].as_u64() != run_id.parse::<u64>().ok() {
                return Err(Reason::Contract);
            }
            if let Some(response) = outcome.evidence.response.as_deref() {
                http::same(&found["receipt"]["response_id"], response)?;
            }
        }
        let complete = match receipt["status"].as_str() {
            Some("completed") => true,
            Some("failed" | "interrupted" | "cancelled") => false,
            _ => return Err(Reason::TerminalMissing),
        };
        let run = self.agui_retained(&intent.target, run_id, None).await?;
        if run.complete != complete {
            return Err(Reason::Contract);
        }
        outcome.settled = true;
        outcome.evidence.terminal_at.get_or_insert_with(now);
        if !complete {
            return Err(Reason::TerminalFailed);
        }
        let digest = check_answer(&run.answer, intent)?;
        bind(&mut outcome.evidence.result_digest, &digest)
    }

    pub(super) async fn agui_reference(&self) -> Result<(), Reason> {
        let r = &self.config.reference;
        let run = self.agui_retained(&r.agent, &r.run, Some(r.after)).await?;
        if !run.complete || digest(&run.answer) != digest(&r.answer) {
            return Err(Reason::Contract);
        }
        Ok(())
    }

    async fn agui_retained(
        &self,
        thread: &str,
        run: &str,
        after: Option<u64>,
    ) -> Result<Run, Reason> {
        let mut endpoint = self.cma_url("/api/v1/agui/events");
        endpoint
            .query_pairs_mut()
            .append_pair("thread_id", thread)
            .append_pair("follow", "false");
        if let Some(after) =
            after.or_else(|| run.parse::<u64>().ok().map(|turn| turn.saturating_sub(1)))
        {
            endpoint
                .query_pairs_mut()
                .append_pair("starting_after", &after.to_string());
        }
        let response = self.get_owner(endpoint, false, "text/event-stream").await?;
        parse(Stream::open(response)?, thread, Some(run)).await
    }
}

async fn parse(mut stream: Stream, thread: &str, selected: Option<&str>) -> Result<Run, Reason> {
    let mut run_id = selected.map(str::to_owned);
    let mut started = false;
    let mut terminal = None;
    let mut output = String::new();
    let mut message: Option<(String, bool)> = None;
    while let Some(frame) = stream.next().await? {
        let value = &frame.value;
        http::same(&value["threadId"], thread)?;
        let id = http::id(&value["runId"])?;
        if selected.is_some_and(|selected| selected != id) {
            continue;
        }
        if value["cma:live"] == Value::Bool(true) {
            continue;
        }
        bind(&mut run_id, id)?;
        match value["type"].as_str().ok_or(Reason::Contract)? {
            "RUN_STARTED" if !started && terminal.is_none() => started = true,
            "RUN_FINISHED" | "RUN_ERROR" if started && terminal.is_none() && message.is_none() => {
                terminal =
                    Some(value["type"] == "RUN_FINISHED" && value["outcome"]["type"] == "complete");
            }
            "TEXT_MESSAGE_START" if message.is_none() && terminal.is_none() => {
                let role = value["role"].as_str().ok_or(Reason::Contract)?;
                if !matches!(role, "user" | "assistant") {
                    return Err(Reason::Contract);
                }
                message = Some((
                    http::id(&value["messageId"])?.to_owned(),
                    role == "assistant",
                ));
            }
            "TEXT_MESSAGE_CONTENT" | "TEXT_MESSAGE_END" => {
                let (id, assistant) = message.as_ref().ok_or(Reason::Contract)?;
                http::same(&value["messageId"], id)?;
                if value["type"] == "TEXT_MESSAGE_END" {
                    message = None;
                } else {
                    let text = value["delta"].as_str().ok_or(Reason::Contract)?;
                    if *assistant {
                        output.push_str(text);
                    }
                    if output.len() > 32 * 1024 {
                        return Err(Reason::Contract);
                    }
                }
            }
            "RUN_STARTED" | "RUN_FINISHED" | "RUN_ERROR" | "TEXT_MESSAGE_START" => {
                return Err(Reason::Contract)
            }
            _ => {}
        }
    }
    let complete = terminal.ok_or(Reason::DeliveryLost)?;
    Ok(Run {
        id: run_id.ok_or(Reason::Contract)?,
        answer: output,
        complete,
    })
}

pub(crate) struct AguiReplay {
    agent: String,
    turn: u64,
    cursor: u64,
    started: bool,
    terminal: Option<bool>,
    answer: Vec<u8>,
}

impl Protocol {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "live 8.3-5 stream resume is not yet wired into qualify"
        )
    )]
    pub(crate) fn agui_replay(agent: &str, turn: u64) -> Result<AguiReplay, Reason> {
        Ok(AguiReplay {
            agent: http::id(&Value::from(agent))?.to_owned(),
            turn,
            cursor: turn.checked_sub(1).ok_or(Reason::Contract)?,
            started: false,
            terminal: None,
            answer: Vec::new(),
        })
    }
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "live 8.3-5 stream resume is not yet wired into qualify"
    )
)]
impl AguiReplay {
    pub(crate) fn cursor(&self) -> Option<u64> {
        self.started.then_some(self.cursor)
    }

    pub(crate) fn completed_answer(&self) -> Option<&[u8]> {
        (self.terminal == Some(true)).then_some(self.answer.as_slice())
    }

    // Only the last frame of a projected log entry carries the durable SSE ID.
    // An unfinished message belongs to this connection and is replayed in full.
    #[cfg_attr(
        test,
        expect(
            dead_code,
            reason = "live 8.3-5 stream resume is not yet wired into qualify"
        )
    )]
    pub(crate) async fn resume(
        &mut self,
        replica: &Protocol,
        limit: usize,
    ) -> Result<Duration, Reason> {
        if limit == 0 || self.terminal.is_some() {
            return Err(Reason::Contract);
        }
        let mut endpoint = replica.cma_url("/api/v1/agui/events");
        endpoint
            .query_pairs_mut()
            .append_pair("thread_id", &self.agent)
            .append_pair("turn_id", &self.turn.to_string())
            .append_pair("last_seq_no", &(self.cursor - (self.turn - 1)).to_string())
            .append_pair("follow", "true");
        let started = Instant::now();
        let response = replica
            .get_owner(endpoint, false, "text/event-stream")
            .await?;
        let mut stream = Stream::open(response)?;
        let mut first_complete = None;
        let mut pending = None;
        let mut committed = 0;
        while committed < limit {
            let frame = stream.next().await?.ok_or(Reason::DeliveryLost)?;
            if self.apply(frame, &mut pending)? {
                first_complete.get_or_insert_with(|| started.elapsed());
                committed += 1;
            }
            if self.terminal.is_some() {
                break;
            }
        }
        first_complete.ok_or(Reason::DeliveryLost)
    }

    fn apply(
        &mut self,
        frame: super::sse::Frame,
        pending: &mut Option<ReplayMessage>,
    ) -> Result<bool, Reason> {
        let value = &frame.value;
        http::same(&value["threadId"], &self.agent)?;
        http::same(&value["runId"], &self.turn.to_string())?;
        let sequence = frame.sequence()?;
        if value["cma:live"] == Value::Bool(true) {
            return if sequence.is_none() {
                Ok(false)
            } else {
                Err(Reason::Contract)
            };
        }
        if sequence.is_some_and(|sequence| sequence <= self.cursor) {
            return Err(Reason::Contract);
        }
        let kind = value["type"].as_str().ok_or(Reason::Contract)?;
        if !self.started && (kind != "RUN_STARTED" || sequence != Some(self.turn)) {
            return Err(Reason::Contract);
        }
        match kind {
            "RUN_STARTED" if !self.started => self.started = true,
            "RUN_STARTED" => return Err(Reason::Contract),
            "RUN_FINISHED" | "RUN_ERROR" if pending.is_none() => {
                if sequence.is_none() {
                    return Err(Reason::DeliveryLost);
                }
                self.terminal =
                    Some(kind == "RUN_FINISHED" && value["outcome"]["type"] == "complete");
            }
            "TEXT_MESSAGE_START" if pending.is_none() && sequence.is_none() => {
                let assistant = match value["role"].as_str() {
                    Some("assistant") => true,
                    Some("user") => false,
                    _ => return Err(Reason::Contract),
                };
                *pending = Some(ReplayMessage {
                    id: http::id(&value["messageId"])?.to_owned(),
                    assistant,
                    bytes: Vec::new(),
                });
            }
            "TEXT_MESSAGE_CONTENT" if sequence.is_none() => {
                let message = pending.as_mut().ok_or(Reason::Contract)?;
                http::same(&value["messageId"], &message.id)?;
                let delta = value["delta"].as_str().ok_or(Reason::Contract)?;
                if message.assistant {
                    if self.answer.len() + message.bytes.len() + delta.len() > http::MAX_BODY {
                        return Err(Reason::Contract);
                    }
                    message.bytes.extend_from_slice(delta.as_bytes());
                }
            }
            "TEXT_MESSAGE_END" => {
                let message = pending.take().ok_or(Reason::Contract)?;
                let sequence = sequence.ok_or(Reason::Contract)?;
                http::same(&value["messageId"], &message.id)?;
                if message.id != format!("msg_{sequence}") {
                    return Err(Reason::Contract);
                }
                self.answer.extend_from_slice(&message.bytes);
            }
            "RUN_FINISHED" | "RUN_ERROR" | "TEXT_MESSAGE_START" | "TEXT_MESSAGE_CONTENT" => {
                return Err(Reason::Contract);
            }
            _ if pending.is_some() => return Err(Reason::Contract),
            _ => {}
        }
        if let Some(sequence) = sequence {
            self.cursor = sequence;
        }
        Ok(sequence.is_some())
    }
}

struct ReplayMessage {
    id: String,
    assistant: bool,
    bytes: Vec<u8>,
}

#[cfg(test)]
mod replay_tests {
    use super::*;
    use crate::protocol::sse::Frame;
    use serde_json::json;

    fn frame(
        kind: &str,
        message: Option<&str>,
        delta: Option<&str>,
        sequence: Option<u64>,
    ) -> Frame {
        Frame {
            event: None,
            id: sequence.map(|value| value.to_string()),
            value: json!({
                "threadId": "agent-1", "runId": "7", "type": kind,
                "messageId": message, "role": "assistant", "delta": delta,
                "outcome": {"type": "complete"},
            }),
        }
    }

    #[test]
    fn partial_message_keeps_the_previous_durable_cursor() {
        let mut replay = Protocol::agui_replay("agent-1", 7).unwrap();
        let mut pending = None;
        assert!(replay
            .apply(frame("RUN_STARTED", None, None, Some(7)), &mut pending)
            .unwrap());
        assert!(!replay
            .apply(
                frame("TEXT_MESSAGE_START", Some("msg_8"), None, None),
                &mut pending
            )
            .unwrap());
        assert!(!replay
            .apply(
                frame("TEXT_MESSAGE_CONTENT", Some("msg_8"), Some("€"), None),
                &mut pending
            )
            .unwrap());
        assert_eq!(replay.cursor(), Some(7));
        assert!(replay.answer.is_empty());

        let mut pending = None;
        replay
            .apply(
                frame("TEXT_MESSAGE_START", Some("msg_8"), None, None),
                &mut pending,
            )
            .unwrap();
        replay
            .apply(
                frame("TEXT_MESSAGE_CONTENT", Some("msg_8"), Some("€\n"), None),
                &mut pending,
            )
            .unwrap();
        assert!(replay
            .apply(
                frame("TEXT_MESSAGE_END", Some("msg_8"), None, Some(8)),
                &mut pending
            )
            .unwrap());
        assert!(replay
            .apply(frame("RUN_FINISHED", None, None, Some(9)), &mut pending)
            .unwrap());
        assert_eq!(replay.completed_answer(), Some("€\n".as_bytes()));
        assert_eq!(replay.cursor(), Some(9));
    }
}
