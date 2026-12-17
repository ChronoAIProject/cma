use super::relay::{files, interaction_text, kind, InvalidAttachments};
use cmaeg_core::activity::AttachmentKind;
use serde_json::{json, Value};

#[test]
fn relay_slash_commands_keep_flattening_and_component_fallback() {
    assert_eq!(interaction_text(&json!({})), None);
    assert_eq!(
        interaction_text(&json!({"data":{"name":"status"}})),
        Some("/status".into())
    );
    assert_eq!(
        interaction_text(&json!({"data":{"custom_id":"cd1:opaque"}})),
        Some("cd1:opaque".into())
    );
    assert_eq!(
        interaction_text(&json!({"data":{"name":"run","options":[
            {"name":"text","value":"hello world"}, {"name":"count","value":2},
            {"name":"enabled","value":false}, {"name":"empty","value":null},
            {"name":"nested","value":{"x":1}}, {"name":"missing"}, {"value":"missing"}
        ]}})),
        Some("/run text=hello world count=2 enabled=false empty=null nested={\"x\":1}".into())
    );
}

#[test]
fn relay_attachments_preserve_precedence_and_filter_only_missing_urls() {
    let first = json!({"id":"900","url":"https://example.com/a","content_type":"image/png"});
    let second = json!({"id":"901","url":"https://example.com/b"});
    let mut raw = json!({"attachments":[first, {"id":"902"}],"data":{"resolved":{"attachments":{"second":second}}}});
    assert_eq!(files(&raw, true).unwrap(), vec![&raw["attachments"][0]]);
    raw.as_object_mut().unwrap().remove("attachments");
    assert_eq!(
        files(&raw, true).unwrap(),
        vec![&raw["data"]["resolved"]["attachments"]["second"]]
    );
    assert!(files(&raw, false).unwrap().is_empty());
    raw["data"]["resolved"]["attachments"] = Value::Null;
    assert_eq!(files(&raw, true), Err(InvalidAttachments));
    raw["attachments"] = json!({});
    assert_eq!(files(&raw, false), Err(InvalidAttachments));
    for (mime, expected, name) in [
        ("image/png", AttachmentKind::Image, "image"),
        ("audio/ogg", AttachmentKind::Audio, "audio"),
        ("video/mp4", AttachmentKind::Video, "video"),
        ("IMAGE/png", AttachmentKind::File, "file"),
    ] {
        assert_eq!(kind(&json!({"content_type":mime})), (expected, name));
    }
}
