use super::super::{OutputMessage, OutputText};
use crate::replay_rules::{
    message_finish, output_delta, tool_closure, tool_open, MessageFinish, OutputDelta,
};
use layer2_core::{sandbox::AgentLogKind, AgentId};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(untagged)]
pub enum V2OutputItem {
    Message(OutputMessage),
    Activity(ActivityItem),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ActivityItem {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub server_label: &'static str,
    pub name: String,
    pub arguments: String,
    pub output: Option<String>,
    #[serde(rename = "cma:output", skip_serializing_if = "Option::is_none")]
    pub recorded_output: Option<Value>,
    pub error: Option<Value>,
    pub status: &'static str,
}

/// Events follow immutable log order, while the response retains each item's
/// latest state. Completing a tool never moves events ahead of earlier text.
#[derive(Default)]
pub(super) struct OutputProjection {
    pub items: Vec<V2OutputItem>,
    pub events: Vec<Value>,
    tools: BTreeMap<String, usize>,
    messages: usize,
    open_text: Option<usize>,
    base_index: usize,
}
impl OutputProjection {
    // formal: no decision — Initialize the original item and message coordinates.
    pub(super) fn at(item: usize, message: usize) -> Self {
        Self {
            base_index: item,
            messages: message,
            ..Self::default()
        }
    }
    // formal: core — Apply the original delta position and admit only a new tool call. | replay_rules::output_delta
    pub fn observe(&mut self, kind: &AgentLogKind, agent: &AgentId, turn: u64) {
        match kind {
            AgentLogKind::AgentMessageDelta { offset, content } => {
                match output_delta(*offset, self.open_text) {
                    OutputDelta::Open => {
                        let index = self.base_index + self.items.len();
                        let item = self.message_item(agent, turn, "in_progress", content);
                        self.open_message(index, &item);
                        self.text_delta(index, &item.id, content);
                        self.open_text = Some(self.items.len());
                        self.items.push(V2OutputItem::Message(item));
                    }
                    OutputDelta::Append(position) => {
                        let V2OutputItem::Message(item) = &mut self.items[position] else {
                            unreachable!("open assistant item is a message");
                        };
                        item.content[0].text.push_str(content);
                        let item_id = item.id.clone();
                        self.text_delta(self.base_index + position, &item_id, content);
                    }
                    OutputDelta::Ignore => {}
                }
            }
            AgentLogKind::AgentMessage { content } => self.message(agent, turn, content),
            AgentLogKind::ToolCallStarted {
                call_id,
                title,
                status,
                ..
            } => {
                if !tool_open(self.tools.get(call_id)) {
                    return;
                }
                let item = ActivityItem {
                    id: format!("mcp_{call_id}"),
                    kind: "mcp_call",
                    server_label: "cma",
                    name: title.chars().take(200).collect(),
                    arguments: String::new(),
                    output: None,
                    recorded_output: None,
                    error: None,
                    status: "in_progress",
                };
                let index = self.items.len();
                self.push(
                    "response.output_item.added",
                    json!({"output_index":self.base_index+index,"item":item}),
                );
                self.push(
                    "response.mcp_call.in_progress",
                    json!({"output_index":self.base_index+index,"item_id":item.id}),
                );
                self.items.push(V2OutputItem::Activity(item));
                self.tools.insert(call_id.clone(), index);
                self.tool_update(call_id, status);
            }
            AgentLogKind::ToolCallUpdated {
                call_id,
                status,
                output,
                ..
            } => {
                if let Some(output) = output {
                    self.tool_output(call_id, output);
                }
                self.tool_update(call_id, status);
            }
            AgentLogKind::ToolOutputReported { call_id, output } => {
                self.tool_output(call_id, output)
            }
            _ => {}
        }
    }
    // formal: no decision — Attach the recorded output to the existing activity if present.
    fn tool_output(&mut self, call_id: &str, output: &layer2_core::sandbox::RecordedToolOutput) {
        let Some(&index) = self.tools.get(call_id) else {
            return;
        };
        let V2OutputItem::Activity(item) = &mut self.items[index] else {
            return;
        };
        item.recorded_output = Some(json!(output));
    }
    // formal: core — Close an in-progress tool once and emit its paired events. | replay_rules::tool_closure
    fn tool_update(&mut self, call_id: &str, status: &str) {
        let Some(&index) = self.tools.get(call_id) else {
            return;
        };
        let V2OutputItem::Activity(item) = &mut self.items[index] else {
            return;
        };
        let Some(close) = tool_closure(item.status, status) else {
            return;
        };
        item.status = close.status;
        let item = item.clone();
        self.push(
            close.kind,
            json!({"output_index":self.base_index+index,"item_id":item.id}),
        );
        self.push(
            "response.output_item.done",
            json!({"output_index":self.base_index+index,"item":item}),
        );
    }
    // formal: no decision — Construct the original assistant item and its text.
    pub(super) fn message_item(
        &self,
        agent: &AgentId,
        turn: u64,
        status: &'static str,
        text: &str,
    ) -> OutputMessage {
        OutputMessage {
            id: super::super::retrieve::output_id(agent, turn, self.messages),
            kind: "message",
            status,
            role: "assistant",
            content: vec![OutputText {
                kind: "output_text",
                text: text.into(),
                annotations: vec![],
                logprobs: vec![],
            }],
        }
    }
    // formal: no decision — Emit the original empty item and content opening frames.
    pub(super) fn open_message(&mut self, index: usize, item: &OutputMessage) {
        let mut empty = item.clone();
        empty.status = "in_progress";
        empty.content.clear();
        self.push(
            "response.output_item.added",
            json!({"output_index":index,"item":empty}),
        );
        let mut part = item.content[0].clone();
        part.text.clear();
        self.push(
            "response.content_part.added",
            json!({"output_index":index,"item_id":item.id,"content_index":0,"part":part}),
        );
    }
    // formal: no decision — Emit the supplied text at the original output position.
    pub(super) fn text_delta(&mut self, index: usize, item: &str, text: &str) {
        self.push("response.output_text.delta", json!({"output_index":index,"item_id":item,"content_index":0,"delta":text,"logprobs":[]}));
    }
    // formal: no decision — Emit the three original closing frames in order.
    pub(super) fn finish_message(&mut self, index: usize, item: &OutputMessage) {
        let part = &item.content[0];
        self.push("response.output_text.done", json!({"output_index":index,"item_id":item.id,"content_index":0,"text":part.text,"logprobs":[]}));
        self.push(
            "response.content_part.done",
            json!({"output_index":index,"item_id":item.id,"content_index":0,"part":part}),
        );
        self.push(
            "response.output_item.done",
            json!({"output_index":index,"item":item}),
        );
    }
    // formal: core — Complete the open item or emit a standalone message and its nonempty text. | replay_rules::message_finish
    fn message(&mut self, agent: &AgentId, turn: u64, text: &str) {
        let item = self.message_item(agent, turn, "completed", text);
        self.messages += 1;
        match message_finish(self.open_text.take(), text) {
            MessageFinish::Close(position) => {
                self.finish_message(self.base_index + position, &item);
                self.items[position] = V2OutputItem::Message(item);
            }
            MessageFinish::Standalone { delta } => {
                let index = self.base_index + self.items.len();
                self.open_message(index, &item);
                if delta {
                    self.text_delta(index, &item.id, text);
                }
                self.finish_message(index, &item);
                self.items.push(V2OutputItem::Message(item));
            }
        }
    }
    // formal: no decision — Append an event with its original kind.
    fn push(&mut self, kind: &str, mut body: Value) {
        body["type"] = kind.into();
        self.events.push(body);
    }
}
