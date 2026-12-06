use cmaeg_telegram::{topics::*, Error};
use serde_json::{json, Value};

#[test]
fn general_and_numbered_topics_keep_distinct_methods_and_identifier_types() {
    for (action, general, numbered) in [
        (Mutation::Close, "closeGeneralForumTopic", "closeForumTopic"),
        (
            Mutation::Reopen,
            "reopenGeneralForumTopic",
            "reopenForumTopic",
        ),
        (
            Mutation::Rename { name: "A topic" },
            "editGeneralForumTopic",
            "editForumTopic",
        ),
    ] {
        for (scope, expected) in [
            (Scope::General, general),
            (Scope::Numbered("7".into()), numbered),
        ] {
            let (method, body) = mutation_request("-42", &scope, action).unwrap();
            assert_eq!(method, expected);
            assert_eq!(body["chat_id"], "-42");
            match scope {
                Scope::General => assert!(body.get("message_thread_id").is_none()),
                Scope::Numbered(_) => assert_eq!(body["message_thread_id"], 7),
            }
            if matches!(action, Mutation::Rename { .. }) {
                assert_eq!(body["name"], "A topic");
            } else {
                assert!(body.get("name").is_none());
            }
        }
    }
    assert_eq!(Scope::General.id(), "1");
    assert_eq!(Scope::Numbered("7".into()).id(), "7");
    for topic in ["1", "0", "-1", "0123", "+123", "9223372036854775808"] {
        assert!(!valid_topic(topic));
        assert_eq!(
            mutation_request("-42", &Scope::Numbered(topic.into()), Mutation::Close),
            Err(Error::Rejected)
        );
    }
    for chat in ["0", "100", "-0100", "+100", "-9223372036854775809"] {
        assert!(!valid_chat(chat));
        assert_eq!(
            mutation_request(chat, &Scope::General, Mutation::Close),
            Err(Error::Rejected)
        );
    }
}

#[test]
fn creation_requires_an_exact_name_numbered_topic_and_unsigned_color() {
    let value = json!({"message_thread_id":7,"name":"A topic","icon_color":0});
    let topic = parse_created_topic(&value, "A topic").unwrap();
    assert_eq!((topic.id.as_str(), topic.name.as_str()), ("7", "A topic"));
    for (field, invalid) in [
        ("message_thread_id", json!(1)),
        ("message_thread_id", json!("7")),
        ("name", json!("Other")),
        ("icon_color", json!(-1)),
        ("icon_color", Value::Null),
    ] {
        let mut body = value.clone();
        body[field] = invalid;
        assert!(matches!(
            parse_created_topic(&body, "A topic"),
            Err(Error::Unconfirmed)
        ));
    }
}

#[test]
fn permissions_require_exact_forum_and_bot_with_management_rights() {
    let forum = json!({"id":-42,"type":"supergroup","is_forum":true});
    assert_eq!(validate_forum(&forum, "-42"), Ok(()));
    for (field, invalid) in [
        ("id", json!(-43)),
        ("type", json!("group")),
        ("is_forum", json!(false)),
    ] {
        let mut body = forum.clone();
        body[field] = invalid;
        assert_eq!(validate_forum(&body, "-42"), Err(Error::Rejected));
    }
    for status in ["creator", "administrator"] {
        let mut member =
            json!({"user":{"id":77,"is_bot":true},"status":status,"can_manage_topics":true});
        assert_eq!(validate_topic_member(&member, "77"), Ok(()));
        member["can_manage_topics"] = false.into();
        assert_eq!(
            validate_topic_member(&member, "77"),
            if status == "creator" {
                Ok(())
            } else {
                Err(Error::Rejected)
            }
        );
        member["user"]["id"] = 78.into();
        assert_eq!(validate_topic_member(&member, "77"), Err(Error::Rejected));
    }
}
