use serde_json::{json, Map, Value};

use crate::projection::{
    normalize_session_title, project_item_completed, project_item_started, runtime_metadata_update,
    text_chunk, TurnProjectionState,
};

pub fn build_file_change_diffs(item: &Value) -> Vec<Value> {
    let Some(changes) = item.get("changes").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut diffs = Vec::new();
    for change in changes {
        let Some(path) = change.get("path").and_then(Value::as_str) else {
            continue;
        };
        let (old_text, new_text) =
            if let Some(new_t) = change.get("newText").and_then(Value::as_str) {
                (
                    change
                        .get("oldText")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    new_t.to_owned(),
                )
            } else if let Some(diff_str) = change.get("diff").and_then(Value::as_str) {
                parse_unified_diff(diff_str)
            } else {
                (None, String::new())
            };
        let mut entry = Map::new();
        entry.insert("type".into(), Value::String("diff".into()));
        entry.insert("path".into(), Value::String(path.to_owned()));
        if let Some(old) = old_text {
            entry.insert("oldText".into(), Value::String(old));
        }
        entry.insert("newText".into(), Value::String(new_text));
        diffs.push(Value::Object(entry));
    }
    diffs
}

pub fn parse_unified_diff(diff: &str) -> (Option<String>, String) {
    let mut old_lines = Vec::new();
    let mut new_lines = Vec::new();
    let mut saw_hunk = false;
    let mut saw_old = false;
    for line in diff.lines() {
        if line.starts_with("--- ") || line.starts_with("+++ ") || line.starts_with("diff ") {
            continue;
        }
        if line.starts_with("@@ ") {
            saw_hunk = true;
            continue;
        }
        if !saw_hunk {
            continue;
        }
        if let Some(rest) = line.strip_prefix('-') {
            saw_old = true;
            old_lines.push(rest);
        } else if let Some(rest) = line.strip_prefix('+') {
            new_lines.push(rest);
        } else if let Some(rest) = line.strip_prefix(' ') {
            saw_old = true;
            old_lines.push(rest);
            new_lines.push(rest);
        }
    }
    let join_lines = |lines: Vec<&str>| {
        if lines.is_empty() {
            String::new()
        } else {
            let mut s = lines.join("\n");
            s.push('\n');
            s
        }
    };
    let old = if saw_old {
        Some(join_lines(old_lines))
    } else {
        None
    };
    (old, join_lines(new_lines))
}

pub fn project_history_turns(thread: &Value) -> Vec<Value> {
    let mut updates = Vec::new();
    let mut state = TurnProjectionState::default();
    let Some(turns) = thread.get("turns").and_then(Value::as_array) else {
        return updates;
    };
    for turn in turns {
        let Some(items) = turn.get("items").and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let Some(kind) = item.get("type").and_then(Value::as_str) else {
                continue;
            };
            match kind {
                "userMessage" => {
                    if let Some(parts) = item.get("content").and_then(Value::as_array) {
                        for part in parts {
                            if part.get("type").and_then(Value::as_str) == Some("text") {
                                if let Some(text) = part.get("text").and_then(Value::as_str) {
                                    updates.push(text_chunk("user_message_chunk", text));
                                }
                            }
                        }
                    }
                }
                "agentMessage" => {
                    if let Some(text) = item.get("text").and_then(Value::as_str) {
                        if !text.is_empty() {
                            updates.push(text_chunk("agent_message_chunk", text));
                        }
                    }
                }
                "reasoning" => {
                    let texts = item
                        .get("summary")
                        .or_else(|| item.get("content"))
                        .and_then(Value::as_array);
                    if let Some(parts) = texts {
                        let joined = parts
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !joined.is_empty() {
                            updates.push(text_chunk("agent_thought_chunk", &joined));
                        }
                    }
                }
                _ => {
                    if let Some(started) = project_item_started(item) {
                        updates.push(started);
                    }
                    if let Some(completed) = project_item_completed(item, &mut state) {
                        updates.push(completed);
                    }
                }
            }
        }
    }
    updates
}

pub fn history_title_update(thread: &Value) -> Option<Value> {
    let raw_name = thread.get("name").and_then(Value::as_str);
    let explicit = raw_name
        .filter(|&name| name != "New Agent")
        .and_then(normalize_session_title);
    if let Some(title) = explicit {
        return Some(runtime_metadata_update(
            Some(&title),
            None,
            Some(&title),
            Some("provider_title"),
            None,
            None,
        ));
    }
    let first_input = find_first_user_message_input(thread);
    let preview = thread
        .get("preview")
        .and_then(Value::as_str)
        .and_then(normalize_session_title);
    let fallback_title = first_input
        .as_deref()
        .and_then(normalize_session_title)
        .or(preview)?;
    Some(runtime_metadata_update(
        Some(&fallback_title),
        None,
        Some(&fallback_title),
        Some("prompt_preview"),
        first_input.as_deref(),
        if first_input.is_some() {
            Some("first")
        } else {
            None
        },
    ))
}

fn find_first_user_message_input(thread: &Value) -> Option<String> {
    let turns = thread.get("turns").and_then(Value::as_array)?;
    for turn in turns {
        let Some(items) = turn.get("items").and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            if item.get("type").and_then(Value::as_str) != Some("userMessage") {
                continue;
            }
            let Some(parts) = item.get("content").and_then(Value::as_array) else {
                continue;
            };
            let text = parts
                .iter()
                .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            if normalize_session_title(&text).is_some() {
                return Some(text);
            }
        }
    }
    None
}

pub fn file_change_title(item: &Value) -> String {
    let paths: Vec<&str> = item
        .get("changes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.get("path").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    if paths.is_empty() {
        "Edit files".into()
    } else if paths.len() == 1 {
        format!("Edit {}", paths[0])
    } else {
        format!("Edit {} (+{} more)", paths[0], paths.len() - 1)
    }
}

pub fn build_file_change_locations(item: &Value) -> Vec<Value> {
    item.get("changes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.get("path").and_then(Value::as_str))
                .map(|p| json!({ "path": p }))
                .collect()
        })
        .unwrap_or_default()
}
