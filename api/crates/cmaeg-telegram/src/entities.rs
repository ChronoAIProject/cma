use serde_json::Value;

const MAX_ENTITIES: usize = 128;
const MAX_TEXT_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Default)]
pub struct TelegramMentions {
    pub invalid: bool,
    pub bot: bool,
    pub other: bool,
}

fn span(entity: &Value, units: &[u16]) -> Option<(usize, usize)> {
    let start = usize::try_from(entity["offset"].as_u64()?).ok()?;
    let len = usize::try_from(entity["length"].as_u64()?).ok()?;
    let end = start.checked_add(len)?;
    if len == 0 || start >= units.len() || end > units.len() {
        return None;
    }
    // Both boundaries must be Unicode scalar boundaries, not half a surrogate.
    if (start > 0 && (0xDC00..=0xDFFF).contains(&units[start]))
        || (end < units.len() && (0xDC00..=0xDFFF).contains(&units[end]))
    {
        return None;
    }
    Some((start, end))
}

pub fn mentions(
    message: &Value,
    bot_id: Option<&str>,
    bot_username: Option<&str>,
) -> TelegramMentions {
    let mut result = TelegramMentions::default();
    // Pair entities with their own content. A text field must not borrow caption offsets.
    let (text, entities) = if let Some(text) = message["text"].as_str() {
        (text, message["entities"].as_array())
    } else if let Some(caption) = message["caption"].as_str() {
        (caption, message["caption_entities"].as_array())
    } else {
        return result;
    };
    let field = if message["text"].is_string() {
        "entities"
    } else {
        "caption_entities"
    };
    if message
        .get(field)
        .is_some_and(|v| !v.is_null() && !v.is_array())
    {
        return TelegramMentions {
            invalid: true,
            ..Default::default()
        };
    }
    let Some(entities) = entities else {
        return result;
    };
    if entities.len() > MAX_ENTITIES {
        return TelegramMentions {
            invalid: true,
            ..Default::default()
        };
    }
    if text.len() > MAX_TEXT_BYTES {
        return TelegramMentions {
            invalid: true,
            ..Default::default()
        };
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut addressed = Vec::new();
    let mut excluded = Vec::new();
    for entity in entities {
        let kind = entity["type"].as_str().unwrap_or_default();
        if matches!(kind, "mention" | "text_mention" | "bot_command") {
            let Some((start, end)) = span(entity, &units).filter(|(a, b)| b - a <= 256) else {
                return TelegramMentions {
                    invalid: true,
                    ..Default::default()
                };
            };
            addressed.push((start, end, entity));
        } else if matches!(
            kind,
            "code" | "pre" | "blockquote" | "expandable_blockquote" | "text_link" | "url" | "email"
        ) {
            let Some(range) = span(entity, &units) else {
                return TelegramMentions {
                    invalid: true,
                    ..Default::default()
                };
            };
            excluded.push(range);
        }
    }
    addressed.sort_by_key(|(start, end, _)| (*start, *end));
    if addressed.windows(2).any(|pair| pair[1].0 < pair[0].1) {
        return TelegramMentions {
            invalid: true,
            ..Default::default()
        };
    }
    for (start, end, entity) in addressed {
        if excluded.iter().any(|(a, b)| start < *b && *a < end) {
            continue;
        }
        let Ok(value) = String::from_utf16(&units[start..end]) else {
            return TelegramMentions {
                invalid: true,
                ..Default::default()
            };
        };
        if entity["type"] != "text_mention" {
            // Native ranges cannot select a username prefix/suffix inside a
            // larger token, email or quoted identifier.
            let joined = |unit: u16| {
                unit < 128 && (unit as u8).is_ascii_alphanumeric()
                    || unit == b'_' as u16
                    || unit == b'@' as u16
            };
            if (start > 0 && joined(units[start - 1])) || (end < units.len() && joined(units[end]))
            {
                continue;
            }
        }
        if entity["type"] == "text_mention" {
            if let Some(id) = entity["user"]["id"].as_i64().filter(|id| *id > 0) {
                if bot_id.is_some_and(|bot| id.to_string() == bot) {
                    result.bot = true;
                } else {
                    result.other = true;
                }
            }
        } else {
            let username = if entity["type"] == "bot_command" {
                let Some((command, username)) =
                    value.strip_prefix('/').and_then(|v| v.split_once('@'))
                else {
                    continue;
                };
                if command.is_empty()
                    || command.len() > 32
                    || !command
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    continue;
                }
                username
            } else {
                let Some(username) = value.strip_prefix('@') else {
                    continue;
                };
                username
            };
            if !(5..=32).contains(&username.len())
                || !username
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
            {
                continue;
            }
            if bot_username
                .is_some_and(|bot| username.eq_ignore_ascii_case(bot.trim_start_matches('@')))
            {
                result.bot = true;
            } else {
                result.other = true;
            }
        }
    }
    result
}
