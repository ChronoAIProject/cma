use super::presentation::{asset_metadata, embeds, reply, InvalidPresentation};
use serde_json::{json, Value};

fn message() -> Value {
    json!({"embeds":[{"type":"link","title":"Example","url":"https://example.com/?ex=source",
        "author":{"name":"Author","proxy_icon_url":"https://example.com/proxy"},
        "thumbnail":{"url":"https://cdn.discordapp.com/attachments/99/900/image.png?ex=1&is=2&hm=3&width=20","proxy_url":"https://example.com/old","width":20,"height":30}}]})
}

#[test]
fn preview_canonicalization_removes_only_refreshable_attachment_locators() {
    let mut raw = message();
    let (before, eligible) = embeds(&raw).unwrap();
    assert!(eligible);
    assert_eq!(
        before[0]["thumbnail"]["url"],
        "https://cdn.discordapp.com/attachments/99/900/image.png?width=20"
    );
    assert_eq!(before[0]["url"], "https://example.com/?ex=source");
    assert!(before[0]["author"].get("proxy_icon_url").is_none());
    assert!(before[0]["thumbnail"].get("proxy_url").is_none());
    raw["embeds"][0]["thumbnail"]["url"] =
        "https://cdn.discordapp.com/attachments/99/900/image.png?ex=4&is=5&hm=6&width=20".into();
    raw["embeds"][0]["thumbnail"]["proxy_url"] = "https://example.com/new".into();
    assert_eq!(embeds(&raw).unwrap().0, before);
    for (pointer, value) in [
        ("/embeds/0/title", json!("Changed")),
        ("/embeds/0/url", json!("https://example.com/?ex=changed")),
        (
            "/embeds/0/thumbnail/url",
            json!("https://cdn.discordapp.com/attachments/99/900/image.png?ex=4&width=40"),
        ),
    ] {
        let mut changed = raw.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert_ne!(embeds(&changed).unwrap().0, before);
    }
    for url in [
        "https://example.com/attachments/99/900/a?ex=1",
        "https://cdn.discordapp.com/other/a?ex=1",
        "http://cdn.discordapp.com/attachments/99/900/a?ex=1",
        "https://cdn.discordapp.com:444/attachments/99/900/a?ex=1",
        "not a URL",
    ] {
        raw["embeds"][0]["thumbnail"]["url"] = url.into();
        assert_eq!(embeds(&raw).unwrap().0[0]["thumbnail"]["url"], url);
    }
}

#[test]
fn preview_limits_preserve_structural_errors_and_edit_ineligibility() {
    for values in [
        json!([{"type":"link","title":"界".repeat(257)}]),
        json!([{"type":"link","unknown":true}]),
        json!([{"type":"link","flags":1}]),
        json!([{"type":"link","image":{"flags":64}}]),
        json!(vec![json!({"type":"link"}); 11]),
        json!(vec![
            json!({"type":"link","description":"x".repeat(3001)});
            2
        ]),
    ] {
        assert!(!embeds(&json!({"embeds":values})).unwrap().1);
    }
    for values in [
        Value::Null,
        json!([{"type":"rich"}]),
        json!([{"type":"link","components":[]}]),
        json!([{"type":"link","title":"x".repeat(257),"description":42}]),
        json!([{"type":"link","color":16777216}]),
        json!([{"type":"link","title":"nul\u{0}"}]),
        json!([{"type":"link","fields":[{"name":"Name"}]}]),
        json!(vec![json!({"type":"link"}); 129]),
    ] {
        assert_eq!(embeds(&json!({"embeds":values})), Err(InvalidPresentation));
    }
    assert_eq!(embeds(&json!({})), Ok((vec![], true)));
    let boundary = json!({"embeds":[{"type":"link","title":"界".repeat(256)}]});
    assert!(embeds(&boundary).unwrap().1);
}

#[test]
fn preview_bounded_unknown_fields_still_require_valid_structure() {
    let mut nested = json!({"leaf":"ok"});
    for _ in 0..7 {
        nested = json!({"child":nested});
    }
    for unknown in [nested, json!(vec![0; 129]), json!("x".repeat(32769))] {
        assert_eq!(
            embeds(&json!({"embeds":[{"type":"link","unknown":unknown}]})),
            Err(InvalidPresentation)
        );
    }
}

#[test]
fn reply_metadata_keeps_canonical_snowflakes_and_exact_fields() {
    assert_eq!(reply(&json!({})), Ok(None));
    assert_eq!(reply(&json!({"message_reference":null})), Ok(None));
    let reference = json!({"type":0,"message_id":"800","channel_id":"99","guild_id":"88","fail_if_not_exists":false});
    assert_eq!(
        reply(&json!({"message_reference":reference})),
        Ok(Some(reference.clone()))
    );
    for (field, value) in [
        ("type", json!(1)),
        ("message_id", json!("0800")),
        ("channel_id", json!(99)),
        ("guild_id", Value::Null),
        ("fail_if_not_exists", json!(0)),
        ("unknown", json!(true)),
    ] {
        let mut changed = reference.clone();
        changed[field] = value;
        assert_eq!(
            reply(&json!({"message_reference":changed})),
            Err(InvalidPresentation)
        );
    }
}

#[test]
fn attachment_metadata_keeps_only_bounded_semantic_facts() {
    assert_eq!(
        asset_metadata(&json!({"url":"https://example.com/a","title":null})),
        Ok(None)
    );
    let facts =
        json!({"title":"Report","placeholder":"abc","placeholder_version":1,"duration_secs":2.5});
    assert_eq!(asset_metadata(&facts), Ok(Some(facts.clone())));
    for (field, value) in [
        ("title", json!("x".repeat(4097))),
        ("placeholder", json!(42)),
        ("placeholder_version", json!(-1)),
        ("duration_secs", json!(-0.1)),
        ("duration_secs", json!("2.5")),
    ] {
        let mut changed = facts.clone();
        changed[field] = value;
        assert_eq!(asset_metadata(&changed), Err(InvalidPresentation));
    }
}
