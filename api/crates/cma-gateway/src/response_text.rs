use crate::response_rules::{matches_text, render_reply};
use crate::rules::activity_admission::{join_response_fragments, public_response_fragment};
use serde_json::Value;

/// Select the public text to deliver after an Agent response becomes terminal.
// Proof open — Prove the serde_json traversal, projection of the ordered JSON parts into the verified selection and reply rules.
pub fn response_text(response: &Value) -> String {
    let mut fragments = Vec::new();
    if let Some(output) = response["output"].as_array() {
        for item in output {
            if !matches_text(item["type"].as_str(), "message") {
                continue;
            }
            if let Some(content) = item["content"].as_array() {
                for part in content {
                    if let Some(text) = public_response_fragment(
                        item["type"].as_str(),
                        part["type"].as_str(),
                        part["text"].as_str(),
                    ) {
                        fragments.push(text);
                    }
                }
            }
        }
    }
    render_reply(&join_response_fragments(&fragments))
}
