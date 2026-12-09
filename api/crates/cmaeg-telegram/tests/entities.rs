use cmaeg_telegram::mentions;
use serde_json::{json, Value};

fn bot(message: &Value) -> cmaeg_telegram::TelegramMentions {
    mentions(message, Some("77"), Some("support_bot"))
}

#[test]
fn unicode_boundaries_and_paired_fields() {
    assert!(
        bot(&json!({"text":"😀 @support_bot","entities":[
        {"type":"mention","offset":3,"length":12}]}))
        .bot
    );
    assert!(
        bot(&json!({"caption":"😀 Support","caption_entities":[
        {"type":"text_mention","offset":3,"length":7,"user":{"id":77}}]}))
        .bot
    );
    let split = bot(&json!({"text":"😀 Support","entities":[
        {"type":"text_mention","offset":1,"length":1,"user":{"id":77}}]}));
    assert!(split.invalid);
    assert!(!split.bot);
    assert!(
        !bot(
            &json!({"text":"hi","caption":"@support_bot","caption_entities":[
        {"type":"mention","offset":0,"length":12}]})
        )
        .bot
    );
}

#[test]
fn malformed_spans_and_array_bounds() {
    for (offset, length) in [(0, 0), (0, 99), (u64::MAX, 1), (1, u64::MAX)] {
        assert!(
            bot(&json!({"text":"@support_bot","entities":[
            {"type":"mention","offset":offset,"length":length}]}))
            .invalid
        );
    }
    for value in [json!({}), json!(true), json!(7), json!("bad")] {
        assert!(bot(&json!({"text":"@support_bot","entities":value})).invalid);
    }
    assert!(!bot(&json!({"text":"@support_bot","entities":null})).invalid);
    assert!(bot(&json!({"text":"x","entities":vec![json!({});129]})).invalid);
    assert!(!bot(&json!({"text":"x","entities":vec![json!({});128]})).invalid);
    assert!(bot(&json!({"text":"x".repeat(65537),"entities":[]})).invalid);
    assert!(!bot(&json!({"text":"x".repeat(65536),"entities":[]})).invalid);
    // The source returns before checking text length when entities are absent.
    assert!(!bot(&json!({"text":"x".repeat(65537)})).invalid);
}

#[test]
fn excluded_overlapping_and_joined_ranges() {
    for kind in [
        "code",
        "pre",
        "blockquote",
        "expandable_blockquote",
        "text_link",
        "url",
        "email",
    ] {
        let result = bot(&json!({"text":"@support_bot","entities":[
            {"type":"mention","offset":0,"length":12},
            {"type":kind,"offset":0,"length":12}]}));
        assert!(!result.invalid);
        assert!(!result.bot);
    }
    assert!(
        bot(&json!({"text":"@support_bot","entities":[
        {"type":"mention","offset":0,"length":12},
        {"type":"mention","offset":0,"length":12}]}))
        .invalid
    );
    for (text, offset) in [("mail@support_bot", 4), ("@support_bot_extra", 0)] {
        assert!(
            !bot(&json!({"text":text,"entities":[
            {"type":"mention","offset":offset,"length":12}]}))
            .bot
        );
    }
}

#[test]
fn ids_commands_and_case_preserve_addressing() {
    assert!(
        bot(&json!({"text":"/ask@SUPPORT_BOT","entities":[
        {"type":"bot_command","offset":0,"length":16}]}))
        .bot
    );
    assert!(
        bot(&json!({"text":"Support","entities":[
        {"type":"text_mention","offset":0,"length":7,"user":{"id":88}}]}))
        .other
    );
    assert!(
        !bot(&json!({"text":"Support","entities":[
        {"type":"text_mention","offset":0,"length":7,"user":{"id":"77"}}]}))
        .bot
    );
    let ignored = bot(&json!({"text":"x","entities":[
        {"type":"bold","offset":999,"length":999}]}));
    assert!(!ignored.invalid);
}
