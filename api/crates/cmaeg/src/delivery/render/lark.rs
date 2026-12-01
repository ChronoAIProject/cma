use super::{links::links, text::post_label};
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextKind {
    Text,
    Post,
}

impl TextKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Post => "post",
        }
    }
}

pub(crate) fn content(text: &str, existing: Option<TextKind>) -> (TextKind, Value) {
    if existing == Some(TextKind::Text) {
        return (TextKind::Text, json!({"text":text}));
    }

    let links = links(text);
    if links.is_empty() && existing.is_none() {
        return (TextKind::Text, json!({"text":text}));
    }

    let mut paragraph = Vec::new();
    let mut paragraphs = Vec::new();
    let mut start = 0;
    for link in links {
        push_text(
            &text[start..link.range.start],
            &mut paragraph,
            &mut paragraphs,
        );
        // The parser decodes Markdown entities after source sanitation.
        let label = post_label(&link);
        paragraph.push(json!({"tag":"a","text":label,"href":link.target}));
        start = link.range.end;
    }
    push_text(&text[start..], &mut paragraph, &mut paragraphs);
    if paragraph.is_empty() {
        paragraph.push(json!({"tag":"text","text":""}));
    }
    paragraphs.push(paragraph);
    (TextKind::Post, json!({"en_us":{"content":paragraphs}}))
}

pub(crate) fn matches_content(kind: TextKind, sent: &Value, received: &Value) -> bool {
    if kind == TextKind::Text {
        return received.get("text") == sent.get("text");
    }
    let expected = &sent["en_us"]["content"];
    let actual = received.get("en_us").unwrap_or(received);
    let (Some(expected), Some(received)) = (expected.as_array(), actual["content"].as_array())
    else {
        return false;
    };
    actual.get("title").is_none_or(|title| title == "")
        && expected.len() == received.len()
        && expected.iter().zip(received).all(|(expected, received)| {
            let (Some(expected), Some(received)) = (expected.as_array(), received.as_array())
            else {
                return false;
            };
            expected.len() == received.len()
                && expected.iter().zip(received).all(|(expected, received)| {
                    ["tag", "text", "href"]
                        .iter()
                        .all(|field| expected.get(field) == received.get(field))
                })
        })
}

fn push_text(text: &str, paragraph: &mut Vec<Value>, paragraphs: &mut Vec<Vec<Value>>) {
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            if paragraph.is_empty() {
                paragraph.push(json!({"tag":"text","text":""}));
            }
            paragraphs.push(std::mem::take(paragraph));
        }
        if !line.is_empty() {
            paragraph.push(json!({"tag":"text","text":line}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retained_post_edit_confirms_the_visible_label_and_target() {
        let (_, sent) = content("[guide](https://example.test/docs)", Some(TextKind::Post));
        let mut received = sent["en_us"].clone();
        received["title"] = "".into();
        received["content"][0][0]["style"] = json!([]);
        assert!(matches_content(TextKind::Post, &sent, &received));
        for field in ["text", "href", "tag"] {
            let mut changed = received.clone();
            changed["content"][0][0][field] = "changed".into();
            assert!(!matches_content(TextKind::Post, &sent, &changed), "{field}");
        }
    }

    #[test]
    fn code_and_unsupported_targets_keep_the_plain_text_format() {
        for source in [
            "`https://example.test/code`",
            "[relative](/docs)",
            "[email](mailto:hello@example.test)",
            "[unsafe](javascript:alert(1))",
        ] {
            let (kind, payload) = content(source, None);
            assert!(kind == TextKind::Text, "{source}");
            assert_eq!(payload["text"], source);
        }
    }
}
