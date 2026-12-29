use serde_json::Value;

pub(super) fn response_text(response: &Value) -> String {
    let text = response["output"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "message")
        .flat_map(|item| item["content"].as_array().into_iter().flatten())
        .filter(|part| part["type"] == "output_text")
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    if text.is_empty() {
        "You are signed in. I couldn't finish the follow-up request; please send another message to continue.".into()
    } else {
        let mut end = text.len().min(32 * 1024);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text[..end].into()
    }
}
