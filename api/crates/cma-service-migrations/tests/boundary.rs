use cma_service_migrations::{
    applying, atomic_lifecycle, completed_attempt_matches, completion_link, describe, describing,
    inspect, inspecting, migration_role, mongodb_authority, operator_role, warm_pool_v2, Manifest,
    Release, Result,
};
use mongodb::bson::{doc, Bson, Document};
use mongodb::IndexModel;

const MANIFEST: Manifest = Manifest {
    id: "fixture-v1",
    prerequisites: &[],
    definition: "fixture schema",
    schema_fingerprint: [42; 32],
};
const CHECKSUM: &str = "a67c7b194839b087bc87f1322efa7e253c9465b4d605af358ffa6e4b8126afe7";
const SERVICE: &str = "fixture-service";
const ATTEMPT: &str = "attempt:fixture";

fn completion_row() -> Document {
    doc! {
        "schema": 1_i32,
        "service": SERVICE,
        "migration": "fixture-v1",
        "checksum": CHECKSUM,
        "kind": "completion",
        "attempt": ATTEMPT,
        "fence": 1_i64,
    }
}

fn attempt_row() -> Document {
    doc! {
        "schema": 1_i32,
        "service": SERVICE,
        "migration": "fixture-v1",
        "checksum": CHECKSUM,
        "_id": ATTEMPT,
        "kind": "attempt",
        "outcome": "completed",
        "fence": 1_i64,
    }
}

#[test]
fn completion_link_boundaries() {
    let _: fn(&Document, Manifest, &str) -> Option<(String, i64)> = completion_link;
    let row = completion_row();
    assert_eq!(
        completion_link(&row, MANIFEST, SERVICE),
        Some((ATTEMPT.to_owned(), 1)),
    );

    for (field, invalid) in [
        ("schema", Bson::Int64(1)),
        ("schema", Bson::Int32(0)),
        ("schema", Bson::Int32(2)),
        ("service", Bson::String("other-service".to_owned())),
        ("service", Bson::String(" fixture-service".to_owned())),
        ("service", Bson::String("fixture-service ".to_owned())),
        ("service", Bson::String("FIXTURE-SERVICE".to_owned())),
        ("migration", Bson::String("fixture-v2".to_owned())),
        ("migration", Bson::String(" fixture-v1".to_owned())),
        ("migration", Bson::String("fixture-v1 ".to_owned())),
        ("migration", Bson::String("FIXTURE-V1".to_owned())),
        ("checksum", Bson::String(CHECKSUM.to_uppercase())),
        ("checksum", Bson::String(format!(" {CHECKSUM}"))),
        ("checksum", Bson::String(format!("{CHECKSUM} "))),
        ("kind", Bson::String("attempt".to_owned())),
        ("kind", Bson::String(" completion".to_owned())),
        ("kind", Bson::String("completion ".to_owned())),
        ("kind", Bson::String("Completion".to_owned())),
        ("attempt", Bson::String(String::new())),
        ("attempt", Bson::Int64(1)),
        ("fence", Bson::Int32(1)),
        ("fence", Bson::Double(1.0)),
        ("fence", Bson::String("1".to_owned())),
        ("fence", Bson::Int64(0)),
        ("fence", Bson::Int64(-1)),
        ("fence", Bson::Int64(i64::MIN)),
    ] {
        let mut invalid_row = row.clone();
        invalid_row.insert(field, invalid);
        assert_eq!(
            completion_link(&invalid_row, MANIFEST, SERVICE),
            None,
            "{field}",
        );
    }

    for field in [
        "schema",
        "service",
        "migration",
        "checksum",
        "kind",
        "attempt",
        "fence",
    ] {
        let mut missing_field = row.clone();
        missing_field.remove(field);
        assert_eq!(
            completion_link(&missing_field, MANIFEST, SERVICE),
            None,
            "{field}",
        );
        missing_field.insert(field, Bson::Null);
        assert_eq!(
            completion_link(&missing_field, MANIFEST, SERVICE),
            None,
            "{field}",
        );
    }

    for different_manifest in [
        Manifest {
            schema_fingerprint: [43; 32],
            ..MANIFEST
        },
        Manifest {
            id: "fixture-v2",
            ..MANIFEST
        },
        Manifest {
            prerequisites: &["fixture-v0"],
            ..MANIFEST
        },
        Manifest {
            definition: "other schema",
            ..MANIFEST
        },
    ] {
        assert_eq!(completion_link(&row, different_manifest, SERVICE), None);
    }
    assert_eq!(completion_link(&row, MANIFEST, "other-service"), None);

    let mut blank_attempt = row.clone();
    blank_attempt.insert("attempt", "   ");
    assert_eq!(
        completion_link(&blank_attempt, MANIFEST, SERVICE),
        Some(("   ".to_owned(), 1)),
    );

    let mut row = row;
    row.insert("attempt", "  Attempt:Fixture  ");
    row.insert("fence", i64::MAX);
    row.insert("_id", "ignored");
    assert_eq!(
        completion_link(&row, MANIFEST, SERVICE),
        Some(("  Attempt:Fixture  ".to_owned(), i64::MAX)),
    );
}

#[test]
fn completed_attempt_boundaries() {
    let _: fn(&Document, Manifest, &str, &str, i64) -> bool = completed_attempt_matches;
    let row = attempt_row();
    assert!(completed_attempt_matches(
        &row, MANIFEST, SERVICE, ATTEMPT, 1
    ));

    for (field, invalid) in [
        ("schema", Bson::Int64(1)),
        ("schema", Bson::Int32(0)),
        ("schema", Bson::Int32(2)),
        ("service", Bson::String("other-service".to_owned())),
        ("service", Bson::String(" fixture-service".to_owned())),
        ("service", Bson::String("fixture-service ".to_owned())),
        ("service", Bson::String("FIXTURE-SERVICE".to_owned())),
        ("migration", Bson::String("fixture-v2".to_owned())),
        ("migration", Bson::String(" fixture-v1".to_owned())),
        ("migration", Bson::String("fixture-v1 ".to_owned())),
        ("migration", Bson::String("FIXTURE-V1".to_owned())),
        ("checksum", Bson::String(CHECKSUM.to_uppercase())),
        ("checksum", Bson::String(format!(" {CHECKSUM}"))),
        ("checksum", Bson::String(format!("{CHECKSUM} "))),
        ("_id", Bson::String("Attempt:Fixture".to_owned())),
        ("_id", Bson::String(" attempt:fixture".to_owned())),
        ("_id", Bson::String("attempt:fixture ".to_owned())),
        ("kind", Bson::String("completion".to_owned())),
        ("kind", Bson::String(" attempt".to_owned())),
        ("kind", Bson::String("attempt ".to_owned())),
        ("kind", Bson::String("Attempt".to_owned())),
        ("outcome", Bson::String("running".to_owned())),
        ("outcome", Bson::String("failed".to_owned())),
        ("outcome", Bson::String("interrupted".to_owned())),
        ("outcome", Bson::String("Completed".to_owned())),
        ("outcome", Bson::String(" completed".to_owned())),
        ("outcome", Bson::String("completed ".to_owned())),
        ("fence", Bson::Int32(1)),
        ("fence", Bson::Double(1.0)),
        ("fence", Bson::String("1".to_owned())),
        ("fence", Bson::Int64(0)),
        ("fence", Bson::Int64(2)),
    ] {
        let mut invalid_row = row.clone();
        invalid_row.insert(field, invalid);
        assert!(
            !completed_attempt_matches(&invalid_row, MANIFEST, SERVICE, ATTEMPT, 1),
            "{field}",
        );
    }

    for field in [
        "schema",
        "service",
        "migration",
        "checksum",
        "_id",
        "kind",
        "outcome",
        "fence",
    ] {
        let mut missing_field = row.clone();
        missing_field.remove(field);
        assert!(
            !completed_attempt_matches(&missing_field, MANIFEST, SERVICE, ATTEMPT, 1),
            "{field}",
        );
        missing_field.insert(field, Bson::Null);
        assert!(
            !completed_attempt_matches(&missing_field, MANIFEST, SERVICE, ATTEMPT, 1),
            "{field}",
        );
    }

    assert!(!completed_attempt_matches(
        &row,
        MANIFEST,
        SERVICE,
        "attempt:other",
        1
    ));
    assert!(!completed_attempt_matches(
        &row, MANIFEST, SERVICE, ATTEMPT, 2
    ));
    assert!(!completed_attempt_matches(
        &row,
        MANIFEST,
        "other-service",
        ATTEMPT,
        1
    ));
    let different_manifest = Manifest {
        schema_fingerprint: [43; 32],
        ..MANIFEST
    };
    assert!(!completed_attempt_matches(
        &row,
        different_manifest,
        SERVICE,
        ATTEMPT,
        1,
    ));
    for fence in [0_i64, -1_i64] {
        for invalid in [None, Some(Bson::Null), Some(Bson::Int32(fence as i32))] {
            let mut row = row.clone();
            row.remove("fence");
            if let Some(value) = invalid {
                row.insert("fence", value);
            }
            let matched = completed_attempt_matches(&row, MANIFEST, SERVICE, ATTEMPT, fence);
            assert!(!matched);
        }
    }
    let mut neg_row = row.clone();
    neg_row.insert("fence", -1_i64);
    assert!(!completed_attempt_matches(
        &neg_row, MANIFEST, SERVICE, ATTEMPT, 1
    ));

    // The public verifier compares with the supplied link. The completion
    // receipt is the boundary that filters empty attempt IDs and nonpositive fences.
    let mut row = row;
    row.insert("_id", "");
    for fence in [i64::MIN, -1, 0, i64::MAX] {
        row.insert("fence", fence);
        assert!(completed_attempt_matches(
            &row, MANIFEST, SERVICE, "", fence
        ));
    }
}

#[test]
fn completion_link_matches_only_its_recorded_attempt() {
    const LINK_ID: &str = " Attempt:Fixture ";
    let mut completion = completion_row();
    completion.insert("attempt", LINK_ID);
    completion.insert("_id", ATTEMPT);
    completion.insert("fence", 17_i64);
    let mut linked = attempt_row();
    linked.insert("_id", LINK_ID);
    linked.insert("attempt", ATTEMPT);
    linked.insert("fence", 17_i64);
    let (attempt, fence) = completion_link(&completion, MANIFEST, SERVICE).unwrap();
    assert_eq!((attempt.as_str(), fence), (LINK_ID, 17));
    assert!(completed_attempt_matches(
        &linked, MANIFEST, SERVICE, &attempt, fence,
    ));

    linked.insert("fence", 16_i64);
    assert!(!completed_attempt_matches(
        &linked, MANIFEST, SERVICE, &attempt, fence,
    ));

    linked.insert("fence", 17_i64);
    for other in ["attempt:other", "Attempt:Fixture", " attempt:fixture "] {
        linked.insert("_id", other);
        assert!(!completed_attempt_matches(
            &linked, MANIFEST, SERVICE, &attempt, fence,
        ));
    }
}

#[test]
fn release_validate_boundaries() {
    const REFUSED: &str = "migration requires the service's immutable release identity";
    const VALID_SOURCE: &str = "0123456789abcdef0123456789abcdef01234567";
    const VALID_DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn pin_release_validate<'release>(_: &Release<'release>) {
        let _: fn(&Release<'release>, &str) -> Result<()> = Release::validate;
    }

    let valid_nested = format!("registry.invalid/org/{SERVICE}@sha256:{VALID_DIGEST}");
    let valid_bare = format!("{SERVICE}@sha256:{VALID_DIGEST}");
    for image in [&valid_nested, &valid_bare] {
        let release = Release {
            source: VALID_SOURCE,
            image,
        };
        pin_release_validate(&release);
        assert_eq!(release.validate(SERVICE), Ok(()));
    }

    // Boundary ASCII hex characters ('0', '9', 'a', 'f') across both source and digest.
    for digit in ["0", "9", "a", "f"] {
        let source = digit.repeat(40);
        let digest = digit.repeat(64);
        let image = format!("registry.invalid/{SERVICE}@sha256:{digest}");
        let release = Release {
            source: &source,
            image: &image,
        };
        assert_eq!(release.validate(SERVICE), Ok(()), "{digit}");
    }

    // The current API compares the final repository path segment verbatim, including an empty one,
    // while still rejecting any nonempty service.
    let empty_repo = format!("@sha256:{VALID_DIGEST}");
    let trailing_slash_repo = format!("registry.invalid/@sha256:{VALID_DIGEST}");
    for image in [&empty_repo, &trailing_slash_repo] {
        let release = Release {
            source: VALID_SOURCE,
            image,
        };
        assert_eq!(release.validate(""), Ok(()));
        assert_eq!(release.validate(SERVICE), Err(REFUSED));
    }

    let padded_repo = "registry.invalid/ fixture-service ";
    let uppercase_repo = "registry.invalid/FIXTURE-SERVICE";
    let nonterminal_service = "registry.invalid/fixture-service/other";
    let double_separator_repo = "registry.invalid/other@sha256:earlier/fixture-service";
    let prefix_repo = "registry.invalid/prefix-fixture-service";
    let nested_repo = "registry.invalid/org/fixture-service";
    let leading_service = "fixture-service/other";
    for (repository, service, expected) in [
        (padded_repo, " fixture-service ", Ok(())),
        (padded_repo, SERVICE, Err(REFUSED)),
        (uppercase_repo, "FIXTURE-SERVICE", Ok(())),
        (uppercase_repo, SERVICE, Err(REFUSED)),
        (nonterminal_service, SERVICE, Err(REFUSED)),
        (double_separator_repo, SERVICE, Err(REFUSED)),
        (prefix_repo, SERVICE, Err(REFUSED)),
        (nested_repo, "org/fixture-service", Err(REFUSED)),
        (leading_service, SERVICE, Err(REFUSED)),
    ] {
        let image = format!("{repository}@sha256:{VALID_DIGEST}");
        let release = Release {
            source: VALID_SOURCE,
            image: &image,
        };
        assert_eq!(release.validate(service), expected, "{repository:?}");
    }

    // Reject every ASCII neighbor outside '0'..='9' and 'a'..='f' at first, middle and last
    // positions of both source and digest.
    for bad in ['/', ':', 'A', 'F', '`', 'g', ' '] {
        for pos in [0, 19, 39] {
            let mut bytes = [b'0'; 40];
            bytes[pos] = bad as u8;
            let source = std::str::from_utf8(&bytes).unwrap();
            let release = Release {
                source,
                image: &valid_nested,
            };
            assert_eq!(
                release.validate(SERVICE),
                Err(REFUSED),
                "source {bad:?} at {pos}",
            );
        }
        for pos in [0, 31, 63] {
            let mut bytes = [b'a'; 64];
            bytes[pos] = bad as u8;
            let digest = std::str::from_utf8(&bytes).unwrap();
            let image = format!("registry.invalid/{SERVICE}@sha256:{digest}");
            let release = Release {
                source: VALID_SOURCE,
                image: &image,
            };
            assert_eq!(
                release.validate(SERVICE),
                Err(REFUSED),
                "digest {bad:?} at {pos}",
            );
        }
    }

    let short_source = "a".repeat(39);
    let long_source = "a".repeat(41);
    let padded_source = format!(" {VALID_SOURCE}");
    let trailing_padded_source = format!("{VALID_SOURCE} ");
    let utf8_source = format!("é{}", "a".repeat(38));
    let empty_digest = format!("registry.invalid/{SERVICE}@sha256:");
    let short_digest = format!("registry.invalid/{SERVICE}@sha256:{}", "b".repeat(63));
    let long_digest = format!("registry.invalid/{SERVICE}@sha256:{}", "b".repeat(65));
    let leading_padded_digest = format!("registry.invalid/{SERVICE}@sha256: {VALID_DIGEST}");
    let padded_digest = format!("{valid_nested} ");
    let utf8_digest = format!("registry.invalid/{SERVICE}@sha256:é{}", "b".repeat(62));
    let trailing_slash = format!("registry.invalid/{SERVICE}/@sha256:{VALID_DIGEST}");
    let doubled_digest = format!("{valid_nested}@sha256:{VALID_DIGEST}");
    let wrong_algo = format!("registry.invalid/{SERVICE}@sha512:{VALID_DIGEST}");
    let upper_algo = format!("registry.invalid/{SERVICE}@SHA256:{VALID_DIGEST}");
    let tagged = format!("registry.invalid/{SERVICE}:v1.0.0");

    let nested = valid_nested.as_str();
    let bare = valid_bare.as_str();
    let source_tail = trailing_padded_source.as_str();
    let digest_head = leading_padded_digest.as_str();
    for (source, image, service, label) in [
        ("", nested, SERVICE, "source-empty"),
        (short_source.as_str(), nested, SERVICE, "source-39"),
        (long_source.as_str(), nested, SERVICE, "source-41"),
        (padded_source.as_str(), nested, SERVICE, "source-padded"),
        (source_tail, nested, SERVICE, "source-trailing-space"),
        (utf8_source.as_str(), nested, SERVICE, "source-utf8"),
        (VALID_SOURCE, "", SERVICE, "image-empty"),
        (VALID_SOURCE, empty_digest.as_str(), SERVICE, "digest-empty"),
        (VALID_SOURCE, short_digest.as_str(), SERVICE, "digest-63"),
        (VALID_SOURCE, long_digest.as_str(), SERVICE, "digest-65"),
        (VALID_SOURCE, digest_head, SERVICE, "digest-head"),
        (
            VALID_SOURCE,
            padded_digest.as_str(),
            SERVICE,
            "digest-padded",
        ),
        (VALID_SOURCE, utf8_digest.as_str(), SERVICE, "digest-utf8"),
        (
            VALID_SOURCE,
            trailing_slash.as_str(),
            SERVICE,
            "trailing-slash",
        ),
        (VALID_SOURCE, bare, "", "empty-service-only"),
        (
            VALID_SOURCE,
            doubled_digest.as_str(),
            SERVICE,
            "doubled-sha256",
        ),
        (VALID_SOURCE, wrong_algo.as_str(), SERVICE, "wrong-algo"),
        (VALID_SOURCE, upper_algo.as_str(), SERVICE, "upper-algo"),
        (VALID_SOURCE, tagged.as_str(), SERVICE, "tag-not-digest"),
        (VALID_SOURCE, nested, "other-service", "wrong-service"),
        (
            VALID_SOURCE,
            nested,
            " fixture-service",
            "leading-space-service",
        ),
        (
            VALID_SOURCE,
            nested,
            "fixture-service ",
            "trailing-space-service",
        ),
        (VALID_SOURCE, nested, "FIXTURE-SERVICE", "upper-service"),
    ] {
        let release = Release { source, image };
        let result: Result<()> = release.validate(service);
        assert_eq!(result, Err(REFUSED), "{label}");
    }
}

#[tokio::test]
async fn manifest_lookup_keeps_first_exact_registration() {
    use cma_service_migrations::Runner;

    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .expect("valid fixture client options");
    let manifests = [
        Manifest {
            id: "fixture-v1-extra",
            definition: "prefix only",
            ..MANIFEST
        },
        MANIFEST,
        Manifest {
            definition: "later duplicate",
            ..MANIFEST
        },
    ];
    let runner = Runner::new(&client.database("fixture"), "ledger", SERVICE, &manifests);
    let found = runner.manifest("fixture-v1").expect("exact registration");
    assert_eq!(found.definition, "fixture schema");
    assert_eq!(found.checksum(), CHECKSUM);
    assert_eq!(runner.manifest("fixture").err(), Some("unknown migration"));
    assert_eq!(
        runner.manifest("FIXTURE-V1").err(),
        Some("unknown migration")
    );
}

#[test]
fn manifest_checksum_and_roles_boundaries() {
    fn clone_value<T: Clone>(value: &T) -> T {
        value.clone()
    }
    fn copy_value<T: Copy>(value: T) -> T {
        value
    }

    let _: fn(Manifest) -> String = Manifest::checksum;
    let _: fn(&str, &str) -> Document = operator_role;
    let _: fn(Document, &str, &str) -> Document = migration_role;

    assert_eq!(MANIFEST.checksum(), CHECKSUM);
    assert_eq!(clone_value(&MANIFEST).checksum(), CHECKSUM);
    assert_eq!(copy_value(MANIFEST).checksum(), CHECKSUM);

    let ab_c = Manifest {
        id: "ab",
        prerequisites: &[],
        definition: "c",
        schema_fingerprint: [0; 32],
    };
    let a_bc = Manifest {
        id: "a",
        prerequisites: &[],
        definition: "bc",
        schema_fingerprint: [0; 32],
    };
    assert_eq!(
        ab_c.checksum(),
        "8185d7bcdea210804656963c87ff42714e5f4e14a74f856c4d45f14744a5d967",
    );
    assert_eq!(
        a_bc.checksum(),
        "d264f32326996bc3602a591e17c95fa8a6b6b696c0c25ea616a4a6650cbbe818",
    );
    let ordered = Manifest {
        id: "id",
        prerequisites: &["a", "b"],
        definition: "def",
        schema_fingerprint: [0; 32],
    };
    let reversed = Manifest {
        prerequisites: &["b", "a"],
        ..ordered
    };
    let merged = Manifest {
        prerequisites: &["ab"],
        ..ordered
    };
    assert_ne!(ordered.checksum(), reversed.checksum());
    assert_ne!(ordered.checksum(), merged.checksum());

    let operator = operator_role("fixture_db", "fixture_ledger");
    assert_eq!(
        operator,
        doc! {
            "createRole": "fixture_ledger_operator",
            "privileges": [{
                "resource": {"db": "fixture_db", "collection": "fixture_ledger"},
                "actions": ["find", "insert", "update", "createCollection"],
            }],
            "roles": [],
        },
    );

    let base_role = doc! {
        "createRole": "fixture_migrator",
        "privileges": [{
            "resource": {"db": "fixture_db", "collection": "fixture_rows"},
            "actions": ["find", "update"],
        }],
        "roles": [],
    };
    let extended = migration_role(base_role, "fixture_db", "fixture_ledger");
    assert_eq!(
        extended,
        doc! {
            "createRole": "fixture_migrator",
            "privileges": [
                {
                    "resource": {"db": "fixture_db", "collection": "fixture_rows"},
                    "actions": ["find", "update"],
                },
                {
                    "resource": {"db": "fixture_db", "collection": "fixture_ledger"},
                    "actions": ["find", "insert", "update", "createCollection"],
                },
                {
                    "resource": {"db": "fixture_db", "collection": ""},
                    "actions": ["listCollections"],
                },
            ],
            "roles": [],
        },
    );
    assert_eq!(
        migration_role(extended.clone(), "fixture_db", "fixture_ledger"),
        extended,
    );
}

#[test]
fn mongodb_authority_boundaries() {
    use mongodb_authority::{
        is_readonly_get_parameter_privilege, verify_shared_schema, SharedSchemaPolicy,
    };

    const REFUSED: &str = "shared-schema MongoDB credential lacks the required database authority";

    fn clone_value<T: Clone>(value: &T) -> T {
        value.clone()
    }
    fn check_markers<T: Copy + Eq + std::fmt::Debug>(value: T) -> T {
        assert_eq!(clone_value(&value), value);
        value
    }

    let _: fn(&Document) -> bool = is_readonly_get_parameter_privilege;
    let _: fn(&Document, &str, &Document) -> Result<()> = verify_shared_schema;

    assert_eq!(SharedSchemaPolicy::default(), SharedSchemaPolicy::Isolated);
    assert_eq!(
        check_markers(SharedSchemaPolicy::Isolated),
        SharedSchemaPolicy::Isolated,
    );
    assert_eq!(
        check_markers(SharedSchemaPolicy::SharedSchema),
        SharedSchemaPolicy::SharedSchema,
    );
    assert_ne!(
        SharedSchemaPolicy::Isolated,
        SharedSchemaPolicy::SharedSchema,
    );
    assert_eq!(format!("{:?}", SharedSchemaPolicy::Isolated), "Isolated");
    assert_eq!(
        format!("{:?}", SharedSchemaPolicy::SharedSchema),
        "SharedSchema",
    );

    let readonly_get_param = doc! {
        "resource": {"cluster": true},
        "actions": ["getParameter"],
    };
    assert!(is_readonly_get_parameter_privilege(&readonly_get_param));
    for invalid in [
        doc! {"resource": {"cluster": false}, "actions": ["getParameter"]},
        doc! {"resource": {"cluster": 1_i32}, "actions": ["getParameter"]},
        doc! {"resource": {"cluster": true, "db": "fixture_db"}, "actions": ["getParameter"]},
        doc! {"resource": {"anyResource": true}, "actions": ["getParameter"]},
        doc! {"resource": {"cluster": true}, "actions": ["getParameter"], "extra": 1_i32},
        doc! {"resource": {"cluster": true}, "actions": []},
        doc! {"resource": {"cluster": true}, "actions": ["setParameter"]},
        doc! {"resource": {"cluster": true}, "actions": ["listDatabases"]},
        doc! {"resource": {"cluster": true}, "actions": ["getParameter", "setParameter"]},
        doc! {"resource": {"cluster": true}, "actions": ["getParameter", "getParameter"]},
        doc! {"resource": {"cluster": true}, "actions": ["GetParameter"]},
        doc! {"resource": {"cluster": true}, "actions": [1_i32]},
        doc! {"resource": {"db": "fixture_db", "collection": ""}, "actions": ["getParameter"]},
        doc! {"actions": ["getParameter"]},
        doc! {"resource": {"cluster": true}},
    ] {
        assert!(!is_readonly_get_parameter_privilege(&invalid), "{invalid}");
    }

    let required = operator_role("fixture_db", "fixture_ledger");
    let user = doc! {"user": "fixture-user", "db": "fixture_db"};
    let exact_grants = required.get_array("privileges").unwrap().clone();
    let status = |users: Vec<Document>, privileges: Vec<Bson>| {
        doc! {
            "authInfo": {
                "authenticatedUsers": users,
                "authenticatedUserPrivileges": privileges,
            },
        }
    };

    let exact_status = status(vec![user.clone()], exact_grants.clone());
    assert_eq!(
        verify_shared_schema(&exact_status, "fixture_db", &required),
        Ok(()),
    );

    let mut with_get_param = exact_grants.clone();
    with_get_param.push(Bson::Document(readonly_get_param.clone()));
    let get_param_status = status(vec![user.clone()], with_get_param);
    assert_eq!(
        verify_shared_schema(&get_param_status, "fixture_db", &required),
        Ok(()),
    );

    let db_wide = vec![Bson::Document(doc! {
        "resource": {"db": "fixture_db", "collection": ""},
        "actions": ["find", "insert", "update", "createCollection"],
    })];
    let wide_status = status(vec![user.clone()], db_wide);
    assert_eq!(
        verify_shared_schema(&wide_status, "fixture_db", &required),
        Ok(()),
    );

    let second = doc! {"user": "other-user", "db": "fixture_db"};
    let missing_action = vec![Bson::Document(doc! {
        "resource": {"db": "fixture_db", "collection": "fixture_ledger"},
        "actions": ["find", "insert", "update"],
    })];
    let mut with_other_db = exact_grants.clone();
    with_other_db.push(Bson::Document(doc! {
        "resource": {"db": "other_db", "collection": "fixture_ledger"},
        "actions": ["find"],
    }));
    let mut with_set_param = exact_grants.clone();
    with_set_param.push(Bson::Document(doc! {
        "resource": {"cluster": true},
        "actions": ["setParameter"],
    }));
    let only_get_param = vec![Bson::Document(readonly_get_param)];
    for bad in [
        doc! {},
        status(vec![], exact_grants.clone()),
        status(vec![user.clone(), second], exact_grants.clone()),
        status(vec![user.clone()], missing_action),
        status(vec![user.clone()], with_other_db),
        status(vec![user.clone()], with_set_param),
        status(vec![user.clone()], only_get_param),
    ] {
        assert_eq!(
            verify_shared_schema(&bad, "fixture_db", &required),
            Err(REFUSED),
            "{bad}",
        );
    }

    let wrong_db_required = operator_role("other_db", "fixture_ledger");
    let valid_status = status(vec![user], exact_grants);
    assert_eq!(
        verify_shared_schema(&valid_status, "fixture_db", &wrong_db_required),
        Err(REFUSED),
    );
}

#[tokio::test]
async fn schema_scope_and_deterministic_helpers_boundaries() {
    fn assert_error<E: std::error::Error>(_: &E) {}

    let _: fn() -> bool = applying;
    let _: fn() -> bool = describing;
    let _: fn() -> bool = inspecting;
    let _: fn(&str, &str, u64) -> String = atomic_lifecycle::debt_key;
    let _: fn(&str) -> u16 = atomic_lifecycle::sandbox_shard_id;
    let _: fn() -> IndexModel = atomic_lifecycle::revive_drain_index;
    let _: fn() -> IndexModel = atomic_lifecycle::agent_log_sequence_index;
    let _: fn() -> Vec<IndexModel> = atomic_lifecycle::outbox_debt_indexes;
    let _: fn(&str) -> u16 = warm_pool_v2::pool_shard_id;
    let _: fn() -> Vec<IndexModel> = warm_pool_v2::lane_releases_indexes;
    let _: fn() -> Vec<IndexModel> = warm_pool_v2::pool_claim_leases_indexes;
    let _: fn() -> Vec<IndexModel> = warm_pool_v2::warm_pool_targets_v2_indexes;

    assert!(!applying());
    assert!(!describing());
    assert!(!inspecting());

    const EMPTY_SHA256: [u8; 32] = [
        0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9,
        0x24, 0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52,
        0xb8, 0x55,
    ];
    let empty_fingerprint = describe(async {
        assert!(describing());
        assert!(inspecting());
        assert!(!applying());
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(empty_fingerprint, EMPTY_SHA256);
    assert_eq!(
        describe(async { Err("fixture-describe-error") }).await,
        Err("fixture-describe-error"),
    );
    assert!(!describing());
    assert!(!inspecting());

    let inspected = inspect(async {
        assert!(!describing());
        assert!(inspecting());
        assert!(!applying());
        Ok(())
    })
    .await
    .unwrap();
    assert!(inspected);
    assert_eq!(
        inspect(async { Err("fixture-inspect-error") }).await,
        Err("fixture-inspect-error"),
    );
    assert!(!inspecting());

    assert_eq!(
        atomic_lifecycle::debt_key("sandbox-a", "credential_revoke", 7),
        "8e9fbd979a2f10250241ac1a4abe7eea1bd1b802537de361d7a4a3c4d157fac0",
    );
    assert_eq!(
        atomic_lifecycle::debt_key("sandbox-a", warm_pool_v2::POOL_CLAIM_CLEANUP, 7),
        "c7dc5c07898e8e41fb7e3ad7916e037b0ee64eb40c3cf7261be408a6e9c9ebb5",
    );
    assert_eq!(warm_pool_v2::SHARD_BUCKET_COUNT, 1024);
    for (key, bucket) in [
        ("", 0_u16),
        ("123456789", 294),
        ("sandbox-a", 222),
        ("☃", 852),
        ("pool-alpha", 898),
    ] {
        assert_eq!(atomic_lifecycle::sandbox_shard_id(key), bucket);
        assert_eq!(warm_pool_v2::pool_shard_id(key), bucket);
        assert!(bucket < warm_pool_v2::SHARD_BUCKET_COUNT);
    }

    let drain_index = atomic_lifecycle::revive_drain_index();
    assert_eq!(drain_index.keys, doc! {"status": 1, "_id": 1});
    assert_eq!(
        drain_index.options.as_ref().and_then(|o| o.name.as_deref()),
        Some("sandboxes_maintenance_page"),
    );

    let seq_index = atomic_lifecycle::agent_log_sequence_index();
    assert_eq!(
        seq_index.keys,
        doc! {"agent_id": 1, "turn_id": 1, "seq_no": 1},
    );
    assert_eq!(
        seq_index.options.as_ref().and_then(|o| o.unique),
        Some(true),
    );
    assert_eq!(
        seq_index
            .options
            .as_ref()
            .and_then(|o| o.partial_filter_expression.as_ref()),
        Some(&doc! {
            "turn_id": {"$exists": true},
            "seq_no": {"$type": "number"},
        }),
    );

    let outbox_indexes = atomic_lifecycle::outbox_debt_indexes();
    assert_eq!(outbox_indexes.len(), 3);
    assert_eq!(outbox_indexes[0].keys, doc! {"debt_key": 1});
    assert_eq!(
        outbox_indexes[0].options.as_ref().and_then(|o| o.unique),
        Some(true),
    );
    assert_eq!(warm_pool_v2::lane_releases_indexes().len(), 1);
    assert_eq!(warm_pool_v2::pool_claim_leases_indexes().len(), 2);
    let target_indexes = warm_pool_v2::warm_pool_targets_v2_indexes();
    assert_eq!(target_indexes.len(), 3);
    let target_names: Vec<_> = target_indexes
        .iter()
        .map(|idx| idx.options.as_ref().and_then(|o| o.name.as_deref()))
        .collect();
    assert_eq!(
        target_names,
        [
            Some("warm_pool_targets_v2_non_retired_shard"),
            Some("warm_pool_targets_v2_live_lane_mode"),
            Some("warm_pool_targets_v2_reclaim_eligibility"),
        ],
    );

    let read_error =
        atomic_lifecycle::ReviveDrainError::Read(mongodb::error::Error::custom("fixture"));
    let missing_id = atomic_lifecycle::ReviveDrainError::MissingRowIdentifier;
    let missing_rows = atomic_lifecycle::ReviveDrainError::MissingPredecessorEvidence {
        row_ids: vec![Bson::from("sbx-1")],
    };
    assert_error(&read_error);
    assert_error(&missing_id);
    assert_error(&missing_rows);
    assert_eq!(
        read_error.to_string(),
        "Numbered Revive drain verification failed",
    );
    assert_eq!(
        missing_id.to_string(),
        "Numbered Revive drain row has no identifier",
    );
    let expected_rows = format!(
        "Numbered Revive drain required for Sandbox rows {:?}",
        [Bson::from("sbx-1")],
    );
    assert_eq!(missing_rows.to_string(), expected_rows);
    assert!(missing_rows.to_string().contains("sbx-1"));
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn migration_followup_requires_a_completion_receipt() {
    use cma_service_migrations::Runner;
    use mongodb::Client;
    use serde_json::json;

    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(&uri).await.unwrap();
    let database = client.database(&format!(
        "migration_boundary_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let password = uuid::Uuid::new_v4().to_string();
    database
        .run_command(
            doc! {"createUser":"fixture_worker","pwd":&password,"roles":["readWrite","dbAdmin"]},
        )
        .await
        .unwrap();
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.credential = Some(
        mongodb::options::Credential::builder()
            .username("fixture_worker".to_owned())
            .password(password)
            .source(database.name().to_owned())
            .build(),
    );
    let db = Client::with_options(options)
        .unwrap()
        .database(database.name());
    let dependent = Manifest {
        id: "fixture-v2",
        prerequisites: &[MANIFEST.id],
        definition: "fixture with a prerequisite",
        ..MANIFEST
    };
    let runner = Runner::new(&db, "fixture_ledger", SERVICE, &[MANIFEST, dependent]);
    let release = || {
        Release {
        source: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        image: "example.invalid/fixture-service@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    }
    };
    assert_eq!(
        runner
            .prepare_after_completion(
                MANIFEST,
                CHECKSUM,
                release(),
                || async { Ok(true) },
                || async { panic!("premature follow-up dispatched") }
            )
            .await,
        Err("migration completion is required before follow-up preparation")
    );
    for invalid in ["\u{3000}".to_owned(), "é".repeat(1025)] {
        assert_eq!(
            runner.activate(&invalid).await,
            Err("a bounded reviewed drain evidence reference is required")
        );
    }
    runner
        .activate("fixture startup writers drained")
        .await
        .unwrap();
    assert_eq!(
        runner
            .apply(
                dependent,
                &dependent.checksum(),
                release(),
                || async { Ok(false) },
                || async { panic!("migration with an incomplete prerequisite dispatched") },
            )
            .await,
        Err("migration prerequisite is incomplete")
    );
    assert_eq!(
        runner.status(dependent).await.unwrap()["latest_attempt"],
        json!(null)
    );
    assert_eq!(
        runner
            .apply(
                MANIFEST,
                CHECKSUM,
                release(),
                || async { Ok(true) },
                || async { panic!("ready migration dispatched") }
            )
            .await,
        Ok(json!({"migration": "fixture-v1", "outcome": "completed"}))
    );
    let receipt = db
        .collection::<Document>("fixture_ledger")
        .find_one(doc! {"_id":"completed:fixture-v1"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.get_str("migration").unwrap(), "fixture-v1");
    assert_eq!(receipt.get_i32("schema").unwrap(), 1);
    assert_eq!(receipt.get_i64("fence").unwrap(), 2);
    assert_eq!(
        runner
            .apply(
                MANIFEST,
                CHECKSUM,
                release(),
                || async { Ok(true) },
                || async { panic!("completed migration dispatched") }
            )
            .await,
        Ok(json!({"migration": "fixture-v1", "outcome": "already_completed"}))
    );
    let ready = std::sync::atomic::AtomicBool::new(false);
    assert_eq!(
        runner
            .prepare_after_completion(
                MANIFEST,
                CHECKSUM,
                release(),
                || async { Ok(ready.load(std::sync::atomic::Ordering::Relaxed)) },
                || async {
                    ready.store(true, std::sync::atomic::Ordering::Relaxed);
                    Ok(())
                }
            )
            .await,
        Ok(json!({"migration": "fixture-v1", "outcome": "prepared"}))
    );
    assert_eq!(
        db.collection::<Document>("fixture_ledger")
            .find_one(doc! {"_id":"completed:fixture-v1"})
            .await
            .unwrap(),
        Some(receipt)
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn migration_marker_checks_typed_versions() {
    use cma_service_migrations::{marker, marker_int32, marker_with_fields};
    use mongodb::Client;

    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(&uri).await.unwrap();
    let db = client.database(&format!(
        "migration_boundary_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let rows = db.collection::<Document>("markers");
    assert!(!marker(&db, "markers", "version", "value", &[1, 2], 2)
        .await
        .unwrap());
    rows.insert_one(doc! {"_id":"version","value":1_i64})
        .await
        .unwrap();
    assert!(!marker(&db, "markers", "version", "value", &[1, 2], 2)
        .await
        .unwrap());
    let strict = marker_int32(&db, "markers", "version", "value", &[1, 2], 2)
        .await
        .unwrap_err();
    assert_eq!(
        strict.get_custom::<&'static str>().copied(),
        Some("migration marker malformed")
    );
    for (value, message) in [
        (
            Bson::Int64(i64::from(i32::MAX) + 1),
            "migration marker malformed",
        ),
        (Bson::Int32(3), "unsupported prior schema version"),
    ] {
        rows.update_one(doc! {"_id":"version"}, doc! {"$set":{"value":value}})
            .await
            .unwrap();
        let error = marker(&db, "markers", "version", "value", &[1, 2], 2)
            .await
            .unwrap_err();
        assert_eq!(error.get_custom::<&'static str>().copied(), Some(message));
    }
    let error = marker_with_fields(
        &db,
        "markers",
        "version",
        "value",
        &[1, 2],
        2,
        doc! {"expected":true},
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.get_custom::<&'static str>().copied(),
        Some("migration marker fields malformed")
    );
    rows.update_one(doc! {"_id":"version"}, doc! {"$set":{"value":2_i32}})
        .await
        .unwrap();
    assert!(marker_int32(&db, "markers", "version", "value", &[1, 2], 2)
        .await
        .unwrap());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable replica-set MongoDB fixture"]
async fn legacy_observer_requires_a_consistent_completion_fence() {
    use cma_service_migrations::Runner;
    use mongodb::{bson::DateTime, Client};

    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(&uri).await.unwrap();
    let db = client.database(&format!(
        "migration_boundary_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let runner = Runner::new(&db, "fixture_ledger", SERVICE, &[MANIFEST]);
    let ledger = db.collection::<Document>("fixture_ledger");
    ledger
        .insert_many([
            doc! {
                "_id": "runner", "schema": 1_i32, "kind": "lock", "service": SERVICE,
                "fence": 7_i64, "expires_at": DateTime::from_millis(i64::MAX),
                "holder": ATTEMPT, "active": "fixture-v1", "checksum": CHECKSUM,
                "pending": false, "strict": false,
            },
            doc! {
                "_id": ATTEMPT, "schema": 1_i32, "kind": "attempt", "service": SERVICE,
                "migration": "fixture-v1", "checksum": CHECKSUM, "legacy": true,
                "fence": 7_i64, "outcome": "completed", "effect_dispatched": false,
                "finished_at": DateTime::from_millis(1),
            },
        ])
        .await
        .unwrap();
    assert_eq!(
        runner
            .legacy_startup(
                MANIFEST,
                || async { panic!("an active equal-fence lock must fail before inspection") },
                async { panic!("the observer must not dispatch a competing migration") },
            )
            .await,
        Err("competing migration completion unavailable")
    );
    assert_eq!(
        ledger
            .count_documents(doc! {"kind":"attempt"})
            .await
            .unwrap(),
        1
    );
    db.drop().await.unwrap();
}
