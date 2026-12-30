use cma_effective_config::{
    EncodeError, Labels, Mode, Origin, ReadPhase, Reason, Recorder, Registry, Scope, Service,
    Setting, StartupMetadata,
};
use serde_json::{json, Value};
use time::OffsetDateTime;
use uuid::Uuid;

const NAME_100: &str = concat!(
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
);
const NAME_101: &str = concat!(
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0123456789",
    "0",
);
const LABEL_32: &str = concat!("0123456789", "0123456789", "0123456789", "01");
const LABEL_33: &str = concat!("0123456789", "0123456789", "0123456789", "012");

const _: [(); 100] = [(); NAME_100.len()];
const _: [(); 101] = [(); NAME_101.len()];
const _: [(); 32] = [(); LABEL_32.len()];
const _: [(); 33] = [(); LABEL_33.len()];

macro_rules! registry {
    ($kind:ty, $setting:expr $(,)?) => {{
        static SETTING: Setting<$kind> = $setting;
        Registry::new(Service::WebBuild, const { &[SETTING.descriptor()] })
    }};
}

#[test]
fn setting_names_keep_the_identifier_grammar() {
    macro_rules! cases {
        ($($name:expr => $accepted:expr),+ $(,)?) => {
            [$(
                (
                    $name,
                    registry!(bool, Setting::boolean($name, Scope::Serve, ReadPhase::Startup)),
                    $accepted,
                ),
            )+]
        };
    }

    for (name, registry, accepted) in cases![
        "" => false,
        "-" => true,
        "." => true,
        "_" => true,
        "a" => true,
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_.-" => true,
        NAME_100 => true,
        NAME_101 => false,
        " Good" => false,
        "Good " => false,
        "Good Name" => false,
        "Good!" => false,
        "Good\"" => false,
        "Good#" => false,
        "Good$" => false,
        "Good%" => false,
        "Good&" => false,
        "Good'" => false,
        "Good(" => false,
        "Good)" => false,
        "Good*" => false,
        "Good;" => false,
        "Good<" => false,
        "Good=" => false,
        "Good>" => false,
        "Good?" => false,
        "Good\\" => false,
        "Good]" => false,
        "Good^" => false,
        "Good|" => false,
        "Good}" => false,
        "Good~" => false,
        "Good\t" => false,
        "Good\r" => false,
        "Good/Name" => false,
        "Good:" => false,
        "Good@" => false,
        "Good[" => false,
        "Good`" => false,
        "Good{" => false,
        "Good+" => false,
        "Good," => false,
        "Good\n" => false,
        "Good\0" => false,
        "Good\x7f" => false,
        "Goodé" => false,
    ] {
        if accepted {
            assert!(registry.max_snapshot_bytes().is_ok(), "{name:?}");
        } else {
            assert_eq!(
                registry.max_snapshot_bytes(),
                Err(EncodeError::InvalidRegistry),
                "{name:?}",
            );
        }
    }
}

#[test]
fn descriptor_lists_and_deferred_phase_keep_their_boundaries() {
    static FIRST: Setting<bool> = Setting::boolean("A-1", Scope::Serve, ReadPhase::Startup);
    static SECOND: Setting<bool> = Setting::boolean(NAME_100, Scope::Serve, ReadPhase::Startup);
    static DEPENDENT: Setting<bool> =
        Setting::boolean("Dependent", Scope::Serve, ReadPhase::Startup)
            .with_dependencies(&["A-1", NAME_100]);
    static BAD_DEPENDENCY: Setting<bool> =
        Setting::boolean("Dependent", Scope::Serve, ReadPhase::Startup)
            .with_dependencies(&["A-1", "bad/name"]);

    let empty = Registry::new(Service::WebBuild, &[]);
    assert_eq!(empty.max_snapshot_bytes(), Ok(1024));
    let with_dependencies = Registry::new(
        Service::WebBuild,
        const {
            &[
                DEPENDENT.descriptor(),
                SECOND.descriptor(),
                FIRST.descriptor(),
            ]
        },
    );
    assert!(with_dependencies.max_snapshot_bytes().is_ok());
    let mut recorder = Recorder::new(with_dependencies, Mode::Execution);
    recorder.resolve(&DEPENDENT, true, Origin::Derived);
    recorder.resolve(&SECOND, false, Origin::Env);
    recorder.resolve(&FIRST, true, Origin::Env);
    let metadata = StartupMetadata::at("test", Uuid::nil(), OffsetDateTime::UNIX_EPOCH).unwrap();
    let snapshot = recorder.freeze(metadata).unwrap();
    assert!(snapshot.hash_complete());
    let wire: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
    assert_eq!(wire["settings"].as_array().unwrap().len(), 3);
    assert_eq!(wire["settings"][0]["name"], NAME_100);
    assert_eq!(wire["settings"][1]["name"], "A-1");
    assert_eq!(wire["settings"][2]["name"], "Dependent");
    assert_eq!(wire["settings"][2]["depends_on"], json!(["A-1", NAME_100]));

    let with_invalid_dependency = Registry::new(
        Service::WebBuild,
        const { &[BAD_DEPENDENCY.descriptor(), FIRST.descriptor()] },
    );
    assert_eq!(
        with_invalid_dependency.max_snapshot_bytes(),
        Err(EncodeError::InvalidRegistry),
    );

    let empty_labels = registry!(
        Labels,
        Setting::labels("Label", Scope::Serve, ReadPhase::Startup, &[]),
    );
    assert!(empty_labels.max_snapshot_bytes().is_ok());

    for registry in [
        registry!(
            bool,
            Setting::boolean("Conditional", Scope::Serve, ReadPhase::Conditional),
        ),
        registry!(
            bool,
            Setting::boolean(
                "Operator",
                Scope::OperatorCommand,
                ReadPhase::OperatorCommand,
            ),
        ),
        registry!(
            bool,
            Setting::boolean("Build", Scope::Build, ReadPhase::Build),
        ),
    ] {
        assert!(registry.max_snapshot_bytes().is_ok());
    }

    let deferred = registry!(
        bool,
        Setting::boolean("Deferred", Scope::Serve, ReadPhase::Startup)
            .deferred(Reason::RequestRead)
    );
    assert!(deferred.max_snapshot_bytes().is_ok());
    let missing_reason = registry!(
        bool,
        Setting::boolean("Deferred", Scope::Serve, ReadPhase::Deferred),
    );
    assert_eq!(
        missing_reason.max_snapshot_bytes(),
        Err(EncodeError::InvalidRegistry),
    );
}

#[test]
fn label_spelling_and_projection_keep_the_literal_contract() {
    static CHOICE: Setting<Labels> = Setting::labels(
        "Sample.Choice",
        Scope::Serve,
        ReadPhase::Startup,
        &["_", "Mixed-Case.9", LABEL_32],
    );
    let registry = Registry::new(Service::WebBuild, const { &[CHOICE.descriptor()] });
    for (index, expected) in [(0, "_"), (1, "Mixed-Case.9"), (2, LABEL_32)] {
        let mut recorder = Recorder::new(registry, Mode::Execution);
        recorder.resolve_label(&CHOICE, index, Origin::Env);
        let metadata =
            StartupMetadata::at("test", Uuid::nil(), OffsetDateTime::UNIX_EPOCH).unwrap();
        let snapshot = recorder.freeze(metadata).unwrap();
        assert!(snapshot.hash_complete());
        let wire: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
        assert_eq!(
            wire["settings"],
            json!([{
                "name": "Sample.Choice",
                "kind": "enum",
                "state": "effective",
                "value": expected,
                "source": "env",
                "redacted": false,
            }]),
        );
        assert_eq!(
            wire["coverage"],
            json!({"unresolved_public": [], "errors": []}),
        );
    }

    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve_label(&CHOICE, 3, Origin::Env);
    let metadata = StartupMetadata::at("test", Uuid::nil(), OffsetDateTime::UNIX_EPOCH).unwrap();
    let snapshot = recorder.freeze(metadata).unwrap();
    assert!(!snapshot.hash_complete());
    let wire: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
    assert_eq!(wire["settings"][0]["value"], "[REDACTED]");
    assert_eq!(
        wire["coverage"],
        json!({
            "unresolved_public": ["Sample.Choice"],
            "errors": [{"name": "Sample.Choice", "code": "projection_refused"}],
        }),
    );

    macro_rules! invalid_labels {
        ($($label:expr),+ $(,)?) => {
            [$(
                (
                    $label,
                    registry!(
                        Labels,
                        Setting::labels("Sample.Choice", Scope::Serve, ReadPhase::Startup, &["_", $label]),
                    ),
                ),
            )+]
        };
    }

    for (label, registry) in invalid_labels!["", "A/B", "A B", "Aé", "A:", "A+", "A~", LABEL_33] {
        assert_eq!(
            registry.max_snapshot_bytes(),
            Err(EncodeError::InvalidRegistry),
            "{label:?}",
        );
        let metadata =
            StartupMetadata::at("test", Uuid::nil(), OffsetDateTime::UNIX_EPOCH).unwrap();
        assert_eq!(
            Recorder::new(registry, Mode::Execution)
                .freeze(metadata)
                .err(),
            Some(EncodeError::InvalidRegistry),
            "{label:?}",
        );
    }
}

#[test]
fn an_out_of_range_label_index_keeps_the_projection_refusal() {
    static CHOICE: Setting<Labels> = Setting::labels(
        "Sample.Choice",
        Scope::Serve,
        ReadPhase::Startup,
        &["A", "B"],
    );
    static EMPTY: Setting<Labels> =
        Setting::labels("Sample.Choice", Scope::Serve, ReadPhase::Startup, &[]);
    let choice_registry = Registry::new(Service::WebBuild, const { &[CHOICE.descriptor()] });
    let empty_registry = Registry::new(Service::WebBuild, const { &[EMPTY.descriptor()] });
    for (setting, registry, index) in [
        (&CHOICE, choice_registry, 2),
        (&CHOICE, choice_registry, usize::MAX),
        (&EMPTY, empty_registry, 0),
    ] {
        let mut recorder = Recorder::new(registry, Mode::Execution);
        recorder.resolve_label(setting, index, Origin::Env);
        let metadata =
            StartupMetadata::at("test", Uuid::nil(), OffsetDateTime::UNIX_EPOCH).unwrap();
        let snapshot = recorder.freeze(metadata).unwrap();
        assert!(!snapshot.hash_complete());
        let wire: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
        assert_eq!(
            wire["coverage"],
            json!({
                "unresolved_public": ["Sample.Choice"],
                "errors": [{"code": "projection_refused", "name": "Sample.Choice"}],
            }),
        );
        assert_eq!(
            wire["settings"],
            json!([{
                "name": "Sample.Choice",
                "kind": "enum",
                "state": "effective",
                "value": "[REDACTED]",
                "source": "env",
                "redacted": true,
            }]),
        );
    }
}

#[test]
fn label_refusal_requires_the_registered_public_descriptor() {
    static CHOICE: Setting<Labels> =
        Setting::labels("Sample.Choice", Scope::Serve, ReadPhase::Startup, &["A"]);
    static IMPOSTOR: Setting<Labels> =
        Setting::labels("Sample.Choice", Scope::Serve, ReadPhase::Startup, &["A"]);
    static MASKED: Setting<Labels> =
        Setting::labels("Sample.File_FILE", Scope::Serve, ReadPhase::Startup, &["A"]);
    let registry = Registry::new(
        Service::WebBuild,
        const { &[CHOICE.descriptor(), MASKED.descriptor()] },
    );
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve_label(&CHOICE, 0, Origin::Default);
    recorder.resolve_label(&IMPOSTOR, 1, Origin::Env);
    recorder.resolve_label(&MASKED, 1, Origin::Env);

    let metadata = StartupMetadata::at("test", Uuid::nil(), OffsetDateTime::UNIX_EPOCH).unwrap();
    let snapshot = recorder.freeze(metadata).unwrap();
    assert!(!snapshot.hash_complete());
    let wire: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
    assert_eq!(
        wire["coverage"],
        json!({"unresolved_public": [], "errors": [{"code": "unregistered"}]}),
    );
    assert_eq!(
        wire["registry_hash"],
        "sha256:17b4e16ee1e64dd7a83bfa1539f7ce515421c4e5b1c3b870324f702503c3a0cf",
    );
    assert_eq!(
        wire["settings"],
        json!([
            {
                "name": "Sample.Choice", "kind": "enum", "state": "effective",
                "value": "A", "source": "default", "redacted": false
            },
            {
                "name": "Sample.File_FILE", "kind": "secret", "state": "effective",
                "value": "[REDACTED]", "source": "env", "redacted": true
            }
        ]),
    );
}

#[test]
fn snapshot_metadata_accepts_only_full_ascii_hex_revisions() {
    let forty = "aA09fFeB".repeat(5);
    let sixty_four = "aA09fFeB".repeat(8);
    let all_hex_digits = "0123456789ABCDEFabcdef";
    let cases = [
        (forty[..39].to_owned(), "unknown".into()),
        (forty.clone(), "aa09ffeb".repeat(5)),
        (format!("{forty}0"), "unknown".into()),
        (sixty_four[..63].to_owned(), "unknown".into()),
        (sixty_four.clone(), "aa09ffeb".repeat(8)),
        (format!("{sixty_four}0"), "unknown".into()),
        (String::new(), "unknown".into()),
        (
            format!("{all_hex_digits}{}", &forty[..18]),
            "0123456789abcdefabcdefaa09ffebaa09ffebaa".into(),
        ),
        (format!("G{}", &forty[1..]), "unknown".into()),
        (
            format!("{}g{}", &sixty_four[..32], &sixty_four[33..]),
            "unknown".into(),
        ),
        (format!("{}@", &forty[..39]), "unknown".into()),
        (format!("{}G", &forty[..39]), "unknown".into()),
        (format!("{}`", &forty[..39]), "unknown".into()),
        (format!("{}g", &sixty_four[..63]), "unknown".into()),
        (format!("{}/", &sixty_four[..63]), "unknown".into()),
        (format!("{}:", &sixty_four[..63]), "unknown".into()),
        (format!("{} ", &forty[..39]), "unknown".into()),
        (format!("{}é", &forty[..38]), "unknown".into()),
    ];
    let snapshot_id = Uuid::from_u128(0x00112233_4455_4677_8899_aabbccddeeff);
    let captured_at = OffsetDateTime::from_unix_timestamp(86_399)
        .unwrap()
        .replace_nanosecond(123_456_789)
        .unwrap()
        .to_offset(time::UtcOffset::from_hms(5, 45, 0).unwrap());
    let registry = Registry::new(Service::WebBuild, &[]);
    for (revision, expected) in cases {
        let metadata = StartupMetadata::at(&revision, snapshot_id, captured_at).unwrap();
        let snapshot = Recorder::new(registry, Mode::Execution)
            .freeze(metadata)
            .unwrap();
        let wire: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
        assert_eq!(wire["build_revision"], expected, "{revision:?}");
        assert_eq!(wire["snapshot_id"], "00112233-4455-4677-8899-aabbccddeeff");
        assert_eq!(wire["captured_at"], "1970-01-01T23:59:59.123456789Z");
        assert!(snapshot.hash_complete());
    }
}

#[test]
fn unrepresentable_capture_time_keeps_the_metadata_error() {
    let date = time::Date::from_calendar_date(-1, time::Month::January, 1).unwrap();
    let captured_at = date.midnight().assume_utc();
    for revision in ["aB09cDeF".repeat(5), "synthetic".into()] {
        assert_eq!(
            StartupMetadata::at(&revision, Uuid::nil(), captured_at).err(),
            Some(EncodeError::Metadata),
        );
    }
}

#[path = "boundary/generated.rs"]
mod generated;
#[path = "boundary/observation.rs"]
mod observation;
#[path = "boundary/projection.rs"]
mod projection;
