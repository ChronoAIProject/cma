//! Bounded native addressing facts shared by legacy and followed channel chats.
//! Display names never identify a target or grant execution authority.
use serde_json::Value;

pub const MAX_ENTITIES: usize = 128;

#[derive(Clone, Copy, Default)]
pub struct Mentions {
    pub invalid: bool,
    pub bot: bool,
    pub other: bool,
    pub everyone: bool,
}

pub fn telegram(message: &Value, bot_id: Option<&str>, bot_username: Option<&str>) -> Mentions {
    let facts = cmaeg_telegram::mentions(message, bot_id, bot_username);
    Mentions {
        invalid: facts.invalid,
        bot: facts.bot,
        other: facts.other,
        everyone: false,
    }
}

pub fn lark(message: &Value, own_id: Option<&str>) -> Mentions {
    let mut result = Mentions::default();
    if message
        .get("mentions")
        .is_some_and(|v| !v.is_null() && !v.is_array())
    {
        return Mentions {
            invalid: true,
            ..Default::default()
        };
    }
    let Some(mentions) = message["mentions"].as_array() else {
        return result;
    };
    if mentions.len() > MAX_ENTITIES {
        return Mentions {
            invalid: true,
            ..Default::default()
        };
    }
    let mut keys = std::collections::HashMap::new();
    for mention in mentions {
        let key = mention["key"].as_str().unwrap_or_default();
        let id = mention["id"]["open_id"].as_str().unwrap_or_default();
        if key.len() > 64 || id.len() > 256 {
            return Mentions {
                invalid: true,
                ..Default::default()
            };
        }
        if matches!(key, "@_all" | "_all") || id == "all" {
            result.everyone = true;
            continue;
        }
        if !id.starts_with("ou_") {
            continue;
        }
        if keys.insert(key, id).is_some_and(|previous| previous != id) {
            return Mentions {
                invalid: true,
                ..Default::default()
            };
        }
        if own_id
            .filter(|own| own.starts_with("ou_"))
            .is_some_and(|own| own == id)
        {
            result.bot = true;
        } else {
            result.other = true;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn exact_telegram_ranges_are_paired_bounded_and_not_quoted() {
        for (message, expected) in [
            (
                json!({"text":"😀 @support_bot","entities":[{"type":"mention","offset":3,"length":12}]}),
                true,
            ),
            (
                json!({"text":"😀 Support","entities":[{"type":"text_mention","offset":3,"length":7,"user":{"id":77}}]}),
                true,
            ),
            (
                json!({"text":"😀 /ask@support_bot","entities":[{"type":"bot_command","offset":3,"length":16}]}),
                true,
            ),
            (
                json!({"caption":"😀 Support","caption_entities":[{"type":"text_mention","offset":3,"length":7,"user":{"id":77}}]}),
                true,
            ),
            (
                json!({"text":"😀 Support","entities":[{"type":"text_mention","offset":1,"length":1,"user":{"id":77}}]}),
                false,
            ),
            (
                json!({"text":"mail@support_bot","entities":[{"type":"mention","offset":4,"length":12}]}),
                false,
            ),
            (
                json!({"text":"@support_bot_extra","entities":[{"type":"mention","offset":0,"length":12}]}),
                false,
            ),
            (
                json!({"text":"@support_bot","entities":[{"type":"mention","offset":0,"length":12},{"type":"code","offset":0,"length":12}]}),
                false,
            ),
            (
                json!({"text":"@support_bot","entities":[{"type":"mention","offset":0,"length":12},{"type":"text_mention","offset":0,"length":12,"user":{"id":77}}]}),
                false,
            ),
            (
                json!({"text":"hi","caption":"@support_bot","caption_entities":[{"type":"mention","offset":0,"length":12}]}),
                false,
            ),
            (json!({"text":"@support_bot","entities":{}}), false),
        ] {
            assert_eq!(
                telegram(&message, Some("77"), Some("support_bot")).bot,
                expected,
                "{message}"
            );
        }
        assert!(telegram(&json!({"text":"@support_bot","entities":vec![json!({"type":"mention","offset":0,"length":12});129]}),Some("77"),Some("support_bot")).invalid);
    }
    #[test]
    fn lark_requires_exact_open_id_and_unambiguous_individual_mention() {
        for (mentions, expected) in [
            (json!([{"key":"@_user_1","id":{"open_id":"ou_bot"}}]), true),
            (json!([{"key":"@_user_1","id":{"user_id":"ou_bot"}}]), false),
            (json!([{"key":"@_all","id":{"open_id":"ou_bot"}}]), false),
            (
                json!([{"key":"@_user_1","name":"Bot","id":{"open_id":"ou_other"}}]),
                false,
            ),
            (
                json!([{"key":"@_user_1","id":{"open_id":"ou_bot"}},{"key":"@_user_1","id":{"open_id":"ou_other"}}]),
                false,
            ),
        ] {
            assert_eq!(
                lark(&json!({"mentions":mentions.clone()}), Some("ou_bot")).bot,
                expected,
                "{mentions}"
            );
        }
        assert!(
            !lark(
                &json!({"mentions":[{"key":"@_user_1","id":{"open_id":"ou_bot"}}]}),
                None
            )
            .bot
        );
    }
}
