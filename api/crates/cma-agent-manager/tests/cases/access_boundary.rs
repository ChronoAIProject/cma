use cma_agent_manager::config::{
    access_migration, access_origins,
    config_validation::{parse_canonical_https_origin, validate_mongodb_uri, validate_origin},
};

#[test]
fn origin_and_mongodb_boundaries() {
    assert_eq!(validate_origin("ORIGIN", "HTTP://EXAMPLE.COM:80/"), Ok(()));
    assert_eq!(validate_origin("ORIGIN", "https://example.com"), Ok(()));
    for value in [
        "ftp://example.com",
        "https://operator@example.com",
        "https://:secret@example.com",
        "https://example.com/a",
        "https://example.com?",
        "https://example.com#",
    ] {
        assert_eq!(
            validate_origin("ORIGIN", value),
            Err("ORIGIN must be an HTTP(S) origin without credentials or a path".into())
        );
    }
    assert_eq!(
        parse_canonical_https_origin("ORIGIN", "https://example.com:444"),
        Ok("https://example.com:444".into())
    );
    for value in [
        "http://example.com",
        "https://EXAMPLE.com",
        "https://example.com/",
        "https://example.com:443",
    ] {
        assert_eq!(
            parse_canonical_https_origin("ORIGIN", value),
            Err("ORIGIN must be one canonical absolute HTTPS origin".into())
        );
    }
    assert_eq!(validate_mongodb_uri("mongodb://"), Ok(()));
    assert_eq!(validate_mongodb_uri("mongodb+srv://example.com"), Ok(()));
    assert_eq!(
        validate_mongodb_uri("MongoDB://example.com"),
        Err("CHRONO_MONGODB_URI must use mongodb:// or mongodb+srv://".into())
    );
}

#[test]
fn retained_access_boundaries() {
    let origins = |value: &str| access_origins::retained(&mut |_| Ok(Some(value.into())));
    let four = "https://b.example, https://a.example, https://b.example, https://c.example, https://d.example";
    assert_eq!(
        origins(four).unwrap(),
        [
            "https://b.example",
            "https://a.example",
            "https://c.example",
            "https://d.example"
        ]
    );
    assert_eq!(
        origins(&format!("{four},https://e.example")),
        Err("CHRONO_AGENT_ACCESS_RETAINED_ORIGINS supports at most four origins".into())
    );
    assert_eq!(
        origins(&format!("{four},https://e.example,https://x.example/")),
        Err(
            "CHRONO_AGENT_ACCESS_RETAINED_ORIGINS must be one canonical absolute HTTPS origin"
                .into()
        )
    );
    for value in [",https://a.example", "https://a.example,\u{2003}", "  "] {
        assert_eq!(
            origins(value),
            Err("CHRONO_AGENT_ACCESS_RETAINED_ORIGINS must be one canonical absolute HTTPS origin".into())
        );
    }

    let migration = |revision, origin: &str, agents: &[&str]| {
        let raw = serde_json::json!({"revision":revision,"origin":origin,"agents":agents});
        access_migration::parse(&mut |_| Ok(Some(raw.to_string()))).map(Option::unwrap)
    };
    let a = "agt_0123456789abcdef0123456789abcdef";
    let b = "agt_1123456789abcdef0123456789abcdef";
    let uppercase = "agt_0123456789abcdef0123456789abcdeF";
    let origin = "https://a.example";
    let exact = migration(2_u64, origin, &[b, a, b]).unwrap();
    assert_eq!(exact.agents, [a, b]);
    assert!(exact.includes(a));
    assert!(!exact.includes(uppercase));
    assert!(migration(2, origin, &["*"]).unwrap().includes(uppercase));
    assert_eq!(
        migration(9_223_372_036_854_775_807, origin, &[a; 64])
            .unwrap()
            .agents,
        [a]
    );
    for (revision, agents) in [
        (1, &[a][..]),
        (9_223_372_036_854_775_808, &[a][..]),
        (2, &[a; 65][..]),
        (2, &["*", a][..]),
        (2, &[a, uppercase][..]),
    ] {
        assert_eq!(
            migration(revision, origin, agents).unwrap_err(),
            "CHRONO_AGENT_ACCESS_TRANSPORT_MIGRATION needs revision >= 2 and 1-64 exact Agent IDs, or only '*'"
        );
    }
    assert_eq!(
        migration(1, "http://a.example", &[]).unwrap_err(),
        "CHRONO_AGENT_ACCESS_TRANSPORT_MIGRATION must be one canonical absolute HTTPS origin"
    );
}
