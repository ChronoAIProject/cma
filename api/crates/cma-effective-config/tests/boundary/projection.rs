use cma_effective_config::{
    HttpOrigin, HttpOriginList, Mode, Origin, ReadPhase, Recorder, Registry, Scope, Service,
    Setting, StartupMetadata,
};
use serde_json::{json, Value};
use time::OffsetDateTime;
use uuid::Uuid;

fn wire(recorder: Recorder) -> Value {
    let metadata = StartupMetadata::at("fixture", Uuid::nil(), OffsetDateTime::UNIX_EPOCH).unwrap();
    serde_json::from_slice(recorder.freeze(metadata).unwrap().bytes()).unwrap()
}

#[test]
fn finite_floats_preserve_every_bit_and_refuse_both_infinities_and_nans() {
    static NARROW: Setting<f32> = Setting::float32("NARROW", Scope::Serve, ReadPhase::Startup);
    static WIDE: Setting<f64> = Setting::float64("WIDE", Scope::Serve, ReadPhase::Startup);
    let registry = Registry::new(
        Service::WebBuild,
        const { &[NARROW.descriptor(), WIDE.descriptor()] },
    );
    for (bits32, bits64, expected32, expected64) in [
        (0, 0, Some("00000000"), Some("0000000000000000")),
        (1, 1, Some("00000001"), Some("0000000000000001")),
        (
            0x8000_0000,
            0x8000_0000_0000_0000,
            Some("80000000"),
            Some("8000000000000000"),
        ),
        (
            0x7f7f_ffff,
            0x7fef_ffff_ffff_ffff,
            Some("7f7fffff"),
            Some("7fefffffffffffff"),
        ),
        (
            0xff7f_ffff,
            0xffef_ffff_ffff_ffff,
            Some("ff7fffff"),
            Some("ffefffffffffffff"),
        ),
        (0x7f80_0000, 0x7ff0_0000_0000_0000, None, None),
        (0xff80_0000, 0xfff0_0000_0000_0000, None, None),
        (0x7f80_0001, 0x7ff0_0000_0000_0001, None, None),
        (0xffc0_0001, 0xfff8_0000_0000_0001, None, None),
    ] {
        let mut recorder = Recorder::new(registry, Mode::Execution);
        recorder.resolve(&NARROW, f32::from_bits(bits32), Origin::Default);
        recorder.resolve(&WIDE, f64::from_bits(bits64), Origin::Env);
        let snapshot = wire(recorder);
        for (row, expected) in snapshot["settings"]
            .as_array()
            .unwrap()
            .iter()
            .zip([expected32, expected64])
        {
            assert_eq!(row["value"], expected.unwrap_or("[REDACTED]"));
            assert_eq!(row["redacted"], expected.is_none());
        }
        assert_eq!(snapshot["hash_complete"], expected32.is_some());
        if expected32.is_none() {
            assert_eq!(
                snapshot["coverage"],
                json!({
                    "unresolved_public": ["NARROW", "WIDE"],
                    "errors": [
                        {"name": "NARROW", "code": "projection_refused"},
                        {"name": "WIDE", "code": "projection_refused"}
                    ]
                })
            );
        }
    }
}

fn long_host() -> String {
    [63, 63, 63, 55].map(|length| "a".repeat(length)).join(".")
}

#[test]
fn origins_keep_their_original_text_and_both_length_bounds() {
    static ORIGIN: Setting<HttpOrigin> =
        Setting::http_origin("ORIGIN", Scope::Serve, ReadPhase::Startup);
    let registry = Registry::new(Service::WebBuild, const { &[ORIGIN.descriptor()] });
    let max = format!("https://{}/", long_host().strip_suffix('a').unwrap());
    let normalizes_too_long = format!("https://{}", long_host());
    let raw_too_long = format!("https://{}/", long_host());
    let raw_too_long_after_removing_default_port = format!("https://{}:443/", &long_host()[..243]);
    assert_eq!(
        [
            max.len(),
            normalizes_too_long.len(),
            raw_too_long.len(),
            raw_too_long_after_removing_default_port.len(),
        ],
        [255, 255, 256, 256]
    );
    for (text, accepted) in [
        ("HTTP://MiXeD.example.test:80/", true),
        ("https://[2001:db8::1]:9443/", true),
        (max.as_str(), true),
        (normalizes_too_long.as_str(), false),
        (raw_too_long.as_str(), false),
        (raw_too_long_after_removing_default_port.as_str(), false),
        ("ftp://example.test/", false),
        ("http:///example.test", false),
        ("http:example.test", false),
        ("https://", false),
        ("https://example.test/.", false),
        ("https://example.test/synthetic/..", false),
        ("https://example.test/#", false),
        ("https://example.test/?", false),
        ("https://@example.test/", false),
        ("https://ex%61mple.test/", false),
        ("https://example.test\\", false),
        ("https://exa\tmple.test/", false),
        (" https://example.test/", false),
        ("https://example.test/%2e", false),
        ("https://example.test/\\", false),
        ("https://example.test/\"", false),
        ("https://example.test/ ", false),
        ("https://example.test/\x7f", false),
        ("https://example.test/\t", false),
        ("https://français.example.test/", false),
    ] {
        let mut recorder = Recorder::new(registry, Mode::Execution);
        recorder.resolve_http_origin(&ORIGIN, text, Origin::Env);
        let snapshot = wire(recorder);
        let literal = if accepted { text } else { "[REDACTED]" };
        assert_eq!(snapshot["settings"][0]["value"], literal, "{text:?}");
        assert_eq!(snapshot["settings"][0]["redacted"], !accepted, "{text:?}");
        assert_eq!(snapshot["hash_complete"], accepted, "{text:?}");
    }
}

#[test]
fn origin_lists_keep_order_and_refuse_the_whole_invalid_list() {
    use std::cell::RefCell;

    static ORIGINS: Setting<HttpOriginList> =
        Setting::http_origins("ORIGINS", Scope::Serve, ReadPhase::Startup);
    static PROTECTED: Setting<HttpOriginList> =
        Setting::http_origins("ORIGINS_FILE", Scope::Serve, ReadPhase::Startup);
    struct OriginText(&'static str);
    impl AsRef<str> for OriginText {
        fn as_ref(&self) -> &str {
            assert_ne!(self.0, "never project");
            self.0
        }
    }

    let registry = Registry::new(Service::WebBuild, const { &[ORIGINS.descriptor()] });
    let eight = [
        "http://first.example.test",
        "https://Second.example.test:443/",
        "https://third.example.test/",
        "https://fourth.example.test",
        "https://fifth.example.test",
        "https://sixth.example.test",
        "https://seventh.example.test",
        "http://eighth.example.test:8080",
    ];
    for input in [
        &eight[..0],
        &eight[..],
        &[eight[0], "ftp://example.test"] as &[_],
    ] {
        let mut recorder = Recorder::new(registry, Mode::Execution);
        recorder.resolve_http_origins(&ORIGINS, input, Origin::Env);
        let snapshot = wire(recorder);
        let accepted = input.len() != 2;
        assert_eq!(
            snapshot["settings"][0]["value"],
            if accepted {
                json!(input)
            } else {
                json!("[REDACTED]")
            }
        );
        assert_eq!(snapshot["hash_complete"], accepted);
    }

    let mut recorder = Recorder::new(registry, Mode::Execution);
    let over_limit = std::array::from_fn::<_, 9, _>(|_| OriginText("never project"));
    recorder.resolve_http_origins(&ORIGINS, &over_limit, Origin::Env);
    let snapshot = wire(recorder);
    assert_eq!(snapshot["settings"][0]["value"], "[REDACTED]");
    assert_eq!(
        snapshot["coverage"]["unresolved_public"],
        json!(["ORIGINS"])
    );

    let registry = Registry::new(Service::WebBuild, const { &[PROTECTED.descriptor()] });
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve_http_origins(&PROTECTED, &[OriginText("never project")], Origin::Env);
    let snapshot = wire(recorder);
    assert_eq!(snapshot["settings"][0]["value"], "[REDACTED]");
    assert_eq!(snapshot["hash_complete"], true);

    struct TracedOrigin<'a> {
        text: &'static str,
        reads: &'a RefCell<Vec<&'static str>>,
    }
    impl AsRef<str> for TracedOrigin<'_> {
        fn as_ref(&self) -> &str {
            self.reads.borrow_mut().push(self.text);
            self.text
        }
    }
    let reads = RefCell::new(Vec::new());
    let input = [
        "https://first.example.test",
        "ftp://example.test",
        "https://unused.example.test",
    ]
    .map(|text| TracedOrigin {
        text,
        reads: &reads,
    });
    let registry = Registry::new(Service::WebBuild, const { &[ORIGINS.descriptor()] });
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve_http_origins(&ORIGINS, &input, Origin::Env);
    assert_eq!(
        reads.into_inner(),
        ["https://first.example.test", "ftp://example.test"]
    );
    assert_eq!(wire(recorder)["settings"][0]["value"], "[REDACTED]");
}

#[test]
fn numeric_and_optional_projections_keep_their_full_payloads() {
    use cma_effective_config::PublicProjection;
    use std::time::Duration;

    fn project<T: PublicProjection>(value: T) -> Option<Value> {
        value
            .project()
            .map(|value| serde_json::to_value(value).unwrap())
    }

    assert_eq!(project(false), Some(json!(false)));
    assert_eq!(project(i64::MIN), Some(json!("-9223372036854775808")));
    assert_eq!(project(u64::MAX), Some(json!("18446744073709551615")));
    assert_eq!(
        project(Duration::MAX),
        Some(json!("18446744073709551615999999999"))
    );
    assert_eq!(project(Duration::new(2, 31)), Some(json!("2000000031")));
    assert_eq!(project(None::<u64>), Some(Value::Null));
    assert_eq!(project(Some(0u64)), Some(json!("0")));
    assert_eq!(project(Some(false)), Some(json!(false)));
    assert_eq!(project(Some(-17i64)), Some(json!("-17")));
    assert_eq!(project(Some(Duration::from_nanos(7))), Some(json!("7")));
    assert_eq!(project(Some(f32::INFINITY)), None);
    assert_eq!(project(Some(Some(f64::NAN))), None);
    assert_eq!(project(Some(None::<bool>)), Some(Value::Null));
}
