use crate::response_rules::{matches_text, reply_prefix_end};
use serde_json::Value;

/// Select the public text to deliver after an Agent response becomes terminal.
// Proof open — Prove the serde_json traversal, ordered fragment selection and join, and string projection from the verified UTF-8 bound and exact tag checks.
pub fn response_text(response: &Value) -> String {
    let mut fragments = Vec::new();
    if let Some(output) = response["output"].as_array() {
        for item in output {
            if !matches_text(item["type"].as_str(), "message") {
                continue;
            }
            if let Some(content) = item["content"].as_array() {
                for part in content {
                    if !matches_text(part["type"].as_str(), "output_text") {
                        continue;
                    }
                    if let Some(text) = part["text"].as_str() {
                        fragments.push(text);
                    }
                }
            }
        }
    }
    let text = fragments.join("\n\n");
    match reply_prefix_end(text.as_bytes()) {
        Some(end) => text[..end].into(),
        None => "You are signed in. I couldn't finish the follow-up request; please send another message to continue.".into(),
    }
}
