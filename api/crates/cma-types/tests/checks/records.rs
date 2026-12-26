use cma_types::{resource_access::*, *};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::fmt::Debug;

// Each case supplies a complete input, a literal diagnostic, one different
// value per payload field, and the serialized defaults for optional fields.
struct Case {
    input: Value,
    debug: String,
    alternatives: Value,
    defaults: Value,
}

fn case(input: Value, debug: impl Into<String>, alternatives: Value) -> Case {
    Case {
        input,
        debug: debug.into(),
        alternatives,
        defaults: json!({}),
    }
}

impl Case {
    fn optional(mut self, defaults: Value) -> Self {
        self.defaults = defaults;
        self
    }
}

fn records<T: DeserializeOwned + Serialize + Eq + Debug + Clone>(cases: &[Case]) {
    let decode = |input: &Value| serde_json::from_value::<T>(input.clone()).unwrap();
    for (i, row) in cases.iter().enumerate() {
        let input = &row.input;
        let original = decode(input);
        assert_eq!(format!("{original:?}"), row.debug);
        assert_eq!(serde_json::to_value(original.clone()).unwrap(), *input);
        for (j, other) in cases.iter().enumerate() {
            assert_eq!(original == decode(&other.input), i == j, "{input}");
        }
        for name in input.as_object().unwrap().keys() {
            let mut missing = input.clone();
            missing.as_object_mut().unwrap().remove(name).unwrap();
            if let Some(default) = row.defaults.get(name) {
                let decoded = decode(&missing);
                let mut expected = input.clone();
                expected[name] = default.clone();
                assert_eq!(decoded, decode(&expected), "missing {name} in {input}");
                // None and false may be omitted on output.
                if matches!(
                    name.as_str(),
                    "link" | "requests_only" | "exclude_successful_reads"
                ) {
                    expected = missing;
                }
                assert_eq!(serde_json::to_value(decoded).unwrap(), expected);
            } else {
                assert!(
                    serde_json::from_value::<T>(missing).is_err(),
                    "accepted missing {name} in {input}"
                );
            }

            for alias in [name.to_uppercase(), format!(" {name} ")] {
                let mut alternate = input.clone();
                let value = alternate.as_object_mut().unwrap().remove(name).unwrap();
                alternate[alias] = value;
                assert!(
                    serde_json::from_value::<T>(alternate).is_err(),
                    "accepted alias for {name} in {input}"
                );
            }
            if matches!(name.as_str(), "kind" | "status") {
                for alias in [
                    input[name].as_str().unwrap().to_uppercase(),
                    format!(" {} ", input[name].as_str().unwrap()),
                ] {
                    let mut alternate = input.clone();
                    alternate[name] = Value::String(alias);
                    assert!(
                        serde_json::from_value::<T>(alternate).is_err(),
                        "accepted tag alias in {input}"
                    );
                }
                continue;
            }
            let mut changed = input.clone();
            changed[name] = row
                .alternatives
                .get(name)
                .unwrap_or_else(|| panic!("no second {name} in {input}"))
                .clone();
            let other = decode(&changed);
            assert_ne!(original, other, "ignored {name} in {input}");
            assert_ne!(other, original, "ignored {name} in {input}");
        }
    }
}

#[test]
fn page_and_directory_fields() {
    records::<PageRequest>(&[case(
        json!({"limit":1,"cursor":"c"}),
        r#"PageRequest { limit: 1, cursor: Some("c") }"#,
        json!({"limit":2,"cursor":"d"}),
    )
    .optional(json!({"cursor":null}))]);
    records::<Page<u32>>(&[case(
        json!({"items":[3,1,2],"next_cursor":"c"}),
        r#"Page { items: [3, 1, 2], next_cursor: Some("c") }"#,
        json!({"items":[2,1,3],"next_cursor":"d"}),
    )
    .optional(json!({"next_cursor":null}))]);
    records::<DirectoryQuery>(&[case(
        json!({"limit":1,"cursor":"c","text":"x"}),
        r#"DirectoryQuery { page: PageRequest { limit: 1, cursor: Some("c") }, text: Some("x") }"#,
        json!({"limit":2,"cursor":"d","text":"y"}),
    )
    .optional(json!({"cursor":null,"text":null}))]);
    let identity = json!({"subject":"s","display_name":"S","avatar_url":"a"});
    records::<PublicIdentity>(&[case(
        identity.clone(),
        r#"PublicIdentity { subject: SubjectId("s"), display_name: Some("S"), avatar_url: Some("a") }"#,
        json!({"subject":"t","display_name":"T","avatar_url":"b"}),
    ).optional(json!({"display_name":null,"avatar_url":null}))]);
    records::<RegisteredUser>(&[case(
        json!({"identity":identity,"first_seen_at":"first","last_seen_at":"last"}),
        r#"RegisteredUser { identity: PublicIdentity { subject: SubjectId("s"), display_name: Some("S"), avatar_url: Some("a") }, first_seen_at: "first", last_seen_at: "last" }"#,
        json!({"identity":{"subject":"t"},"first_seen_at":"a","last_seen_at":"b"}),
    )]);
}

#[test]
fn activity_fields() {
    records::<ActivityTarget>(&[
        case(
            json!({"kind":"service","id":"v"}),
            r#"Service(ServiceId("v"))"#,
            json!({"id":"x"}),
        ),
        case(
            json!({"kind":"subject","id":"v"}),
            r#"Subject(SubjectId("v"))"#,
            json!({"id":"x"}),
        ),
        case(
            json!({"kind":"resource","id":"v"}),
            r#"Resource("v")"#,
            json!({"id":"x"}),
        ),
        case(
            json!({"kind":"skill","id":"v"}),
            r#"Skill(SkillId("v"))"#,
            json!({"id":"x"}),
        ),
    ]);
    records::<ActivityOutcome>(&[
        case(json!({"status":"succeeded"}), "Succeeded", json!({})),
        case(
            json!({"status":"failed","code":"x"}),
            r#"Failed("x")"#,
            json!({"code":"y"}),
        ),
        case(
            json!({"status":"refused","code":"x"}),
            r#"Refused("x")"#,
            json!({"code":"y"}),
        ),
    ]);
    let summary = json!({
        "id":"a","at":"t","actor":"b","action":"delete","target":{"kind":"resource","id":"r"},
        "outcome":{"status":"succeeded"},"detail":{"limit":"1"}
    });
    records::<ActivitySummary>(&[case(
        summary.clone(),
        r#"ActivitySummary { id: ActivityId("a"), at: "t", recorded_at: None, actor: Some(SubjectId("b")), action: Delete, target: Some(Resource("r")), outcome: Succeeded, detail: ActivityDetail({Limit: "1"}) }"#,
        json!({"id":"b","at":"u","actor":"c","action":"read","target":{"kind":"resource","id":"v"},
        "outcome":{"status":"failed","code":"x"},"detail":{"limit":"2"}}),
    ).optional(json!({"actor":null,"target":null,"detail":{}}))]);
    let row: ActivitySummary = serde_json::from_value(summary).unwrap();
    assert_eq!(row.recorded_at, None);
    crate::distinct(|| {
        ["first", "last"].map(|s| ActivitySummary {
            recorded_at: Some(s.into()),
            ..row.clone()
        })
    });
    let detail = |key, value: &str| {
        let mut map = ActivityDetail::new();
        map.record(key, value);
        map
    };
    crate::distinct(|| {
        [
            detail(DetailKey::Limit, "1"),
            detail(DetailKey::Limit, "2"),
            detail(DetailKey::Model, "1"),
        ]
    });
    assert_eq!(
        format!("{:?}", detail(DetailKey::Limit, "1")),
        r#"ActivityDetail({Limit: "1"})"#
    );
}

#[test]
fn query_fields_and_independent_switches() {
    records::<ActivityQuery>(&[case(
        json!({"actor":"a","action":"read","result":"failed","channel":"web",
            "recorded_from":"1970-01-01T00:00:00Z","recorded_before":"1970-01-02T00:00:00Z",
            "exclude_successful_reads":true,"requests_only":true,"limit":1,"cursor":"0:c"}),
        r#"ActivityQuery { actor: Some(SubjectId("a")), action: Some(Read), result: Some(Failed), channel: Some(Web), recorded_from: Some("1970-01-01T00:00:00Z"), recorded_before: Some("1970-01-02T00:00:00Z"), exclude_successful_reads: true, requests_only: true, limit: 1, cursor: Some("0:c") }"#,
        json!({"actor":"b","action":"list","result":"refused","channel":"cli",
            "recorded_from":"1969-12-31T00:00:00Z","recorded_before":"1970-01-03T00:00:00Z",
            "exclude_successful_reads":false,"requests_only":false,"limit":2,"cursor":"1:d"}),
    ).optional(json!({"actor":null,"action":null,"result":null,"channel":null,"recorded_from":null,
        "recorded_before":null,"exclude_successful_reads":false,"requests_only":false,"cursor":null}))]);
    for (reads, requests) in [(true, false), (false, true), (false, false), (true, true)] {
        let query: ActivityQuery = serde_json::from_value(json!({
            "limit":1,"exclude_successful_reads":reads,"requests_only":requests
        }))
        .unwrap();
        assert_eq!(
            (query.exclude_successful_reads, query.requests_only),
            (reads, requests)
        );
        let expected = if requests {
            Err(CoreError::InvalidRequest(
                "request history requires one exact actor".into(),
            ))
        } else {
            Ok(())
        };
        assert_eq!(query.validate(), expected);
        let with_actor = ActivityQuery {
            actor: Some(SubjectId::new("s")),
            ..query.clone()
        };
        assert_eq!(with_actor.validate(), Ok(()));
        let output = serde_json::to_value(query).unwrap();
        assert_eq!(
            output.get("exclude_successful_reads"),
            reads.then_some(&Value::Bool(true))
        );
        assert_eq!(
            output.get("requests_only"),
            requests.then_some(&Value::Bool(true))
        );
    }
}

#[test]
fn policy_fields() {
    records::<MemoryPressurePolicy>(&[case(
        json!({"enter_permille":800,"exit_permille":700,"enter_samples":2,"exit_samples":3,"settle_seconds":61}),
        "MemoryPressurePolicy { enter_permille: 800, exit_permille: 700, enter_samples: 2, exit_samples: 3, settle_seconds: 61 }",
        json!({"enter_permille":801,"exit_permille":701,"enter_samples":3,"exit_samples":4,"settle_seconds":62}),
    )]);
}

#[test]
fn owner_and_actor_fields() {
    records::<ResourceOwner>(&[
        case(
            json!({"kind":"person","subject":"p"}),
            r#"Person { subject: SubjectId("p") }"#,
            json!({"subject":"q"}),
        ),
        case(
            json!({"kind":"organization","subject":"p"}),
            r#"Organization { subject: SubjectId("p") }"#,
            json!({"subject":"q"}),
        ),
    ]);
    records::<ResourceActor>(&[
        case(
            json!({"kind":"human","subject":"p"}),
            r#"Human { subject: SubjectId("p") }"#,
            json!({"subject":"q"}),
        ),
        case(
            json!({"kind":"api","subject":"p","delegation_id":"d"}),
            r#"Api { subject: SubjectId("p"), delegation_id: Some("d") }"#,
            json!({"subject":"q","delegation_id":"e"}),
        )
        .optional(json!({"delegation_id":null})),
        case(
            json!({"kind":"trigger","subject":"p","launch_id":"l"}),
            r#"Trigger { subject: SubjectId("p"), launch_id: LaunchId("l") }"#,
            json!({"subject":"q","launch_id":"m"}),
        ),
        case(
            json!({"kind":"channel","bridge_id":"b","grant_id":"g","platform":"p","chat_id":"c","sender_id":"s"}),
            r#"Channel { bridge_id: "b", grant_id: "g", platform: "p", chat_id: "c", sender_id: "s" }"#,
            json!({"bridge_id":"B","grant_id":"G","platform":"P","chat_id":"C","sender_id":"S"}),
        ),
    ]);
}

#[test]
fn selector_and_target_fields() {
    let agent = || {
        case(
            json!({"kind":"agent","agent_id":"a"}),
            r#"Agent { agent_id: AgentId("a") }"#,
            json!({"agent_id":"b"}),
        )
    };
    let sandbox = || {
        case(
            json!({"kind":"sandbox","sandbox_id":"s"}),
            r#"Sandbox { sandbox_id: SandboxId("s") }"#,
            json!({"sandbox_id":"t"}),
        )
    };
    records::<ResourceSelector>(&[agent(), sandbox()]);
    records::<ResourceTarget>(&[
        agent(),
        sandbox(),
        case(
            json!({"kind":"workspace","workspace_id":"w"}),
            r#"Workspace { workspace_id: WorkspaceId("w") }"#,
            json!({"workspace_id":"x"}),
        ),
        case(
            json!({"kind":"worktree","worktree_id":"t"}),
            r#"Worktree { worktree_id: WorktreeId("t") }"#,
            json!({"worktree_id":"u"}),
        ),
    ]);
}

#[test]
fn grant_and_authority_fields() {
    let grant =
        json!({"id":"g","revision":1,"mode":"view","selector":{"kind":"agent","agent_id":"a"}});
    let other =
        json!({"id":"h","revision":1,"mode":"view","selector":{"kind":"agent","agent_id":"a"}});
    let grant_text = r#"ResourceGrantObservation { id: "g", revision: 1, mode: View, selector: Agent { agent_id: AgentId("a") } }"#;
    records::<ResourceGrantObservation>(&[case(
        grant.clone(),
        grant_text,
        json!({"id":"h","revision":2,"mode":"view_write","selector":{"kind":"agent","agent_id":"b"}}),
    )]);
    records::<ResourceAuthorizationBasis>(&[
        case(json!({"kind":"personal_owner"}), "PersonalOwner", json!({})),
        case(json!({"kind":"global_operator"}), "GlobalOperator", json!({})),
        case(json!({"kind":"external_binding","binding_id":"b","generation":1}),
            r#"ExternalBinding { binding_id: "b", generation: 1 }"#,
            json!({"binding_id":"c","generation":2})),
        case(json!({"kind":"share_recipient","subject":"s","share":grant}),
            format!(r#"ShareRecipient {{ subject: SubjectId("s"), share: {grant_text} }}"#),
            json!({"subject":"t","share":other})),
        case(json!({"kind":"organization","issuer":"i","organization":"o","role":"viewer",
            "observed_at":"a","expires_at":"b","share":grant}),
            format!(r#"Organization {{ issuer: "i", organization: SubjectId("o"), role: Viewer, observed_at: "a", expires_at: "b", share: Some({grant_text}) }}"#),
            json!({"issuer":"j","organization":"p","role":"admin","observed_at":"c","expires_at":"d","share":other}))
            .optional(json!({"share":null})),
    ]);
    records::<ResourceAuthorityObservation>(&[case(
        json!({"capabilities":["view_files","interact"],"basis":{"kind":"personal_owner"}}),
        "ResourceAuthorityObservation { capabilities: [ViewFiles, Interact], basis: PersonalOwner }",
        json!({"capabilities":["interact","view_files"],"basis":{"kind":"global_operator"}}),
    )]);
}

#[test]
fn audience_and_share_fields() {
    records::<AgentShareAudience>(&[
        case(json!({"kind":"public"}), "Public", json!({})),
        case(
            json!({"kind":"organization","organization_id":"o"}),
            r#"Organization { organization_id: SubjectId("o") }"#,
            json!({"organization_id":"p"}),
        ),
        case(
            json!({"kind":"users","subjects":["p","q"]}),
            r#"Users { subjects: [SubjectId("p"), SubjectId("q")] }"#,
            json!({"subjects":["q","p"]}),
        ),
    ]);
    let zero = "0".repeat(64);
    let link = json!({"audience":{"kind":"public"},"token_sha256":zero,"accepted_subjects":["p"]});
    let link_text = format!(
        r#"AgentShareLink {{ audience: Public, token_sha256: "{zero}", accepted_subjects: [SubjectId("p")] }}"#
    );
    records::<AgentShareLink>(&[case(
        link.clone(),
        &link_text,
        json!({"audience":{"kind":"users","subjects":["p"]},"token_sha256":"1".repeat(64),"accepted_subjects":["q"]}),
    )]);
    let mut other = link.clone();
    other["accepted_subjects"] = json!(["q"]);
    records::<ResourceShare>(&[case(
        json!({"id":"r","owner":{"kind":"person","subject":"p"},"selector":{"kind":"agent","agent_id":"a"},
            "target_org_id":"","link":link,"mode":"view_write","issuer_actor":{"kind":"human","subject":"p"},
            "created_at":"1970-01-01T00:00:01Z","revoked_at":"1970-01-01T00:00:03Z","revision":1}),
        format!(concat!(r#"ResourceShare {{ id: "r", owner: Person {{ subject: SubjectId("p") }}, "#,
            r#"selector: Agent {{ agent_id: AgentId("a") }}, target_org_id: SubjectId(""), link: Some({}), "#,
            r#"mode: ViewWrite, issuer_actor: Human {{ subject: SubjectId("p") }}, created_at: "1970-01-01T00:00:01Z", "#,
            r#"revoked_at: Some("1970-01-01T00:00:03Z"), revision: 1 }}"#),link_text),
        json!({"id":"s","owner":{"kind":"person","subject":"q"},"selector":{"kind":"agent","agent_id":"b"},
            "target_org_id":"o","link":other,"mode":"view","issuer_actor":{"kind":"human","subject":"q"},
            "created_at":"1970-01-01T00:00:02Z","revoked_at":"1970-01-01T00:00:04Z","revision":2}),
    ).optional(json!({"link":null,"revoked_at":null}))]);
}
