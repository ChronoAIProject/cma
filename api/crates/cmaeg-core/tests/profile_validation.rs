use cmaeg_core::channel::ChannelDefinition;
use cmaeg_core::profile::{
    is_safe_skill_id, EventWorkerProfile, MAX_MODEL_IDENTIFIER_BYTES, MAX_OWNER_SUBJECT_BYTES,
    MAX_PROFILE_NAME_BYTES, MAX_SERVICE_SCOPE_BYTES, MAX_SKILL_ID_BYTES, MAX_SKILL_VERSION_BYTES,
};
use serde_json::{json, Value};

fn profile() -> Value {
    let channel: Value = serde_json::from_str(include_str!("fixtures/channel.json")).unwrap();
    let mut value = channel["profile"].clone();
    value["context"]["skills"] = json!([{"source":"ornn","id":"skill","version":"1"}]);
    value["context"]["mcp_servers"] =
        json!([{"url":"https://tools.example/mcp","auth":{"type":"nyxid_service","slug":"tools"}}]);
    value
}

fn validate(value: Value) -> Result<(), cmaeg_core::ValidationError> {
    serde_json::from_value::<EventWorkerProfile>(value)
        .unwrap()
        .validate()
}

#[test]
fn profile_string_bounds_are_bytes_and_report_the_offending_field() {
    for (pointer, min, max) in [
        ("/metadata/name", 1, MAX_PROFILE_NAME_BYTES),
        ("/metadata/description", 0, 2_000),
        ("/metadata/owner/subject", 1, MAX_OWNER_SUBJECT_BYTES),
        ("/model/service", 1, MAX_MODEL_IDENTIFIER_BYTES),
        ("/model/model", 1, MAX_MODEL_IDENTIFIER_BYTES),
        ("/permission/service_scope/0", 1, MAX_SERVICE_SCOPE_BYTES),
        ("/context/skills/0/id", 1, MAX_SKILL_ID_BYTES),
        ("/context/skills/0/version", 1, MAX_SKILL_VERSION_BYTES),
        ("/context/system_prompt", 0, 32 * 1_024),
    ] {
        for size in [min, max] {
            let mut value = profile();
            *value.pointer_mut(pointer).unwrap() = json!("x".repeat(size));
            validate(value).unwrap_or_else(|error| panic!("{pointer}: {error}"));
        }
        let mut value = profile();
        *value.pointer_mut(pointer).unwrap() = json!("é".repeat(max / 2 + 1));
        assert_eq!(validate(value).unwrap_err().pointer, pointer);
        if min > 0 {
            let mut value = profile();
            *value.pointer_mut(pointer).unwrap() = json!("");
            assert_eq!(validate(value).unwrap_err().pointer, pointer);
        }
    }
}

#[test]
fn rejects_whitespace_only_and_surrounding_whitespace_in_required_profile_identifiers() {
    let invalid_values = [
        "",
        " ",
        "   ",
        "\t\r\n",
        "\u{0085}",
        "\u{00A0}",
        "\u{00A0}\u{3000}",
        "\u{2003}\u{202F}",
        " value",
        "value ",
        " value ",
        "\tvalue",
        "value\n",
        "\u{00A0}value",
        "value\u{3000}",
    ];
    for pointer in [
        "/metadata/name",
        "/metadata/owner/subject",
        "/model/service",
        "/model/model",
        "/permission/service_scope/0",
        "/context/skills/0/id",
        "/context/skills/0/version",
    ] {
        for candidate in invalid_values {
            let mut value = profile();
            *value.pointer_mut(pointer).unwrap() = json!(candidate);
            let error = validate(value)
                .err()
                .unwrap_or_else(|| panic!("{pointer} unexpectedly accepted {candidate:?}"));
            assert_eq!(error.pointer, pointer, "{pointer} {candidate:?}");
        }
    }
}

#[test]
fn reports_exact_indexed_pointers_for_service_scope_and_skill_entries() {
    let mut scope_value = profile();
    scope_value["permission"]["service_scope"] = json!(["github", "   "]);
    assert_eq!(
        validate(scope_value).unwrap_err().pointer,
        "/permission/service_scope/1"
    );

    let mut skill_value = profile();
    skill_value["context"]["skills"] = json!([
        {"source": "ornn", "id": "nyxid"},
        {"source": "ornn", "id": "../evil"}
    ]);
    assert_eq!(
        validate(skill_value).unwrap_err().pointer,
        "/context/skills/1/id"
    );

    let mut channel: Value = serde_json::from_str(include_str!("fixtures/channel.json")).unwrap();
    channel["profile"]["metadata"]["name"] = json!("   ");
    let parsed: EventWorkerProfile = serde_json::from_value(channel["profile"].clone()).unwrap();
    channel["profile_digest"] = json!(parsed.digest());
    let definition: ChannelDefinition = serde_json::from_value(channel).unwrap();
    assert_eq!(
        definition.validate().unwrap_err().pointer,
        "/profile/metadata/name"
    );
}

#[test]
fn enforces_runtime_safe_skill_id_grammar_at_profile_boundary() {
    let valid_max = "x".repeat(MAX_SKILL_ID_BYTES);
    for id in [
        "a",
        "0",
        "nyxid",
        "ornn-agent-manual-cli",
        "skl_alpha",
        "Skill_1-A",
        valid_max.as_str(),
    ] {
        assert!(is_safe_skill_id(id), "{id:?}");
        let mut value = profile();
        value["context"]["skills"][0]["id"] = json!(id);
        validate(value).unwrap_or_else(|error| panic!("{id:?}: {error}"));
    }

    let too_long = "x".repeat(MAX_SKILL_ID_BYTES + 1);
    for id in [
        "",
        "   ",
        "\u{00A0}\u{3000}",
        " skill",
        "skill ",
        "../evil",
        ".hidden",
        "has.dot",
        "my skill",
        "skill/1",
        "skill\\1",
        "skill@1",
        "skl\t1",
        "é",
        too_long.as_str(),
    ] {
        assert!(!is_safe_skill_id(id), "{id:?}");
        let mut value = profile();
        value["context"]["skills"][0]["id"] = json!(id);
        assert_eq!(
            validate(value).unwrap_err().pointer,
            "/context/skills/0/id",
            "{id:?}"
        );
    }
}

#[test]
fn accepts_valid_unicode_and_byte_boundary_profile_names_and_service_scopes() {
    let valid_utf8_name = "é".repeat(MAX_PROFILE_NAME_BYTES / 2);
    for name in [
        "a",
        "Channel agent",
        "NyxBot 蛋糕店订单确认助手",
        valid_utf8_name.as_str(),
    ] {
        let mut value = profile();
        value["metadata"]["name"] = json!(name);
        validate(value).unwrap_or_else(|error| panic!("{name:?}: {error}"));
    }

    let valid_utf8_scope = "é".repeat(MAX_SERVICE_SCOPE_BYTES / 2);
    for scope in [
        "a",
        "chrono-llm-public",
        "aa480b39-3ba0-42af-9c21-10d02885337c",
        valid_utf8_scope.as_str(),
    ] {
        let mut value = profile();
        value["permission"]["service_scope"] = json!([scope]);
        validate(value).unwrap_or_else(|error| panic!("{scope:?}: {error}"));
    }
}

#[test]
fn free_form_profile_fields_still_permit_whitespace() {
    for candidate in [
        "",
        "   ",
        "\u{00A0}\u{3000}",
        " leading",
        "trailing ",
        "\n\t ",
    ] {
        let mut value = profile();
        value["metadata"]["description"] = json!(candidate);
        value["context"]["system_prompt"] = json!(candidate);
        validate(value).unwrap_or_else(|error| panic!("{candidate:?}: {error}"));
    }
}

#[test]
fn rejects_profile_collection_overflow_at_each_public_limit() {
    for (pointer, limit) in [
        ("/permission/service_scope", 64),
        ("/context/skills", 32),
        ("/context/mcp_servers", 8),
    ] {
        let mut value = profile();
        let item = value.pointer(pointer).unwrap()[0].clone();
        *value.pointer_mut(pointer).unwrap() = json!(vec![item.clone(); limit]);
        validate(value.clone()).unwrap();
        value
            .pointer_mut(pointer)
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push(item);
        assert_eq!(validate(value).unwrap_err().pointer, pointer);
    }
}

#[test]
fn rejects_unsupported_profile_schema() {
    let mut value = profile();
    value["schema_version"] = json!(2);
    assert_eq!(validate(value).unwrap_err().pointer, "/schema_version");
}

#[test]
fn environment_limit_counts_json_encoding_overhead() {
    let mut value = profile();
    value["environment"] = json!("x".repeat(64 * 1_024 - 2));
    validate(value.clone()).unwrap();
    value["environment"] = json!("x".repeat(64 * 1_024 - 1));
    assert_eq!(validate(value).unwrap_err().pointer, "/environment");
}

#[test]
fn rejects_non_https_or_overlong_profile_mcp_urls() {
    for url in [
        String::new(),
        "http://tools.example".into(),
        "https://".to_owned() + &"x".repeat(4_096),
    ] {
        let mut value = profile();
        value["context"]["mcp_servers"][0]["url"] = json!(url);
        assert_eq!(
            validate(value).unwrap_err().pointer,
            "/context/mcp_servers/0/url"
        );
    }
    let mut value = profile();
    let prefix = "https://tools.example/";
    value["context"]["mcp_servers"][0]["url"] =
        json!(prefix.to_owned() + &"x".repeat(4_096 - prefix.len()));
    validate(value).unwrap();
}

#[test]
fn rejects_mcp_urls_without_an_explicit_valid_https_host() {
    for url in [
        "https://",
        "https:///path",
        "https://?query=1",
        "https://#fragment",
        "https:// /path",
        "https://user@/path",
        "https://@tools.example/mcp",
        "https://:443/path",
        "https://tools.example:65536/mcp",
        "https://tools.example/\tmcp",
        "https://\\tools.example/mcp",
        "https://a..b/mcp",
        "https://-bad.example/mcp",
        "https://[invalid]/mcp",
    ] {
        let mut value = profile();
        value["context"]["mcp_servers"][0]["url"] = json!(url);
        let error = validate(value).expect_err(url);
        assert_eq!(error.pointer, "/context/mcp_servers/0/url", "{url}");
        assert!(error.message.contains("absolute HTTPS URL"), "{error}");
    }
}

#[test]
fn accepts_absolute_https_mcp_urls() {
    for url in [
        "https://tools.example",
        "https://tools.example:8443/mcp?mode=stream#section",
        "https://192.0.2.1/mcp",
        "https://[2001:db8::1]:8443/mcp",
        "https://tools.example./mcp",
        "https://münchen.example/mcp",
    ] {
        let mut value = profile();
        value["context"]["mcp_servers"][0]["url"] = json!(url);
        validate(value).unwrap_or_else(|error| panic!("{url}: {error}"));
    }
}

#[test]
fn retained_channel_profiles_can_be_read_and_repaired() {
    let mut channel: ChannelDefinition =
        serde_json::from_str(include_str!("fixtures/channel.json")).unwrap();
    channel.profile = serde_json::from_value(profile()).unwrap();
    channel.profile.context.mcp_servers[0].url = "https://".into();
    channel.profile_digest = channel.profile.digest();
    channel.validate().unwrap();
    assert_eq!(
        channel.profile.validate().unwrap_err().pointer,
        "/context/mcp_servers/0/url"
    );
    channel.profile.context.mcp_servers[0].url = "https://tools.example/mcp".into();
    channel.profile.validate().unwrap();
}

#[test]
fn rejects_unknown_fields_in_nested_profile_contracts() {
    for pointer in [
        "",
        "/metadata",
        "/metadata/owner",
        "/model",
        "/permission",
        "/context",
        "/context/skills/0",
        "/context/mcp_servers/0",
        "/context/mcp_servers/0/auth",
    ] {
        let mut value = profile();
        value
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unexpected".into(), json!(true));
        assert!(
            serde_json::from_value::<EventWorkerProfile>(value).is_err(),
            "{pointer}"
        );
    }
}

#[test]
fn digest_pins_semantics_across_json_key_order_and_changes_with_profile_content() {
    let a: EventWorkerProfile = serde_json::from_value(profile()).unwrap();
    let mut b = a.clone();
    b.environment = Some(serde_json::from_str(r#"{"b":1,"a":[2,3]}"#).unwrap());
    let mut c = a.clone();
    c.environment = Some(serde_json::from_str(r#"{"a":[2,3],"b":1}"#).unwrap());
    assert_eq!(b.digest(), c.digest());
    assert_ne!(a.digest(), b.digest());
    c.environment = Some(json!({"a":[3,2],"b":1}));
    assert_ne!(b.digest(), c.digest());
    assert_eq!(a.digest().len(), 71);
}
