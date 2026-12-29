use crate::platform::*;

#[test]
fn visitor_sandbox_defaults_agree() {
    let limits = PlatformLimits::default();
    assert_eq!(
        u32::from(crate::sandbox::SandboxPolicy::default().max_sandboxes_per_visitor),
        limits.visitor_max_sandboxes
    );
    assert_eq!(limits.visitor_max_sandboxes, 1);
}

#[test]
fn sandbox_limits_accept_only_u16_policy_bounds() {
    use crate::sandbox::store::SandboxLimitClass;
    use serde_json;

    for limit in [0, 1, 10, MAX_SANDBOX_LIMIT] {
        let mut settings = PlatformSettings::default();
        settings.limits.max_sandboxes_per_user = limit;
        settings.limits.visitor_max_sandboxes = limit;
        assert!(settings.validate().is_ok(), "refused {limit}");
        let expected = u16::try_from(limit).unwrap();
        assert_eq!(
            SandboxLimitClass::Owner.current_limit(&settings).unwrap(),
            expected
        );
        assert_eq!(
            SandboxLimitClass::Visitor.current_limit(&settings).unwrap(),
            expected
        );
        let roundtrip: PlatformSettings =
            serde_json::from_value(serde_json::to_value(&settings).unwrap()).unwrap();
        assert_eq!(roundtrip, settings);
    }
    for limit in [MAX_SANDBOX_LIMIT + 1, u32::MAX] {
        let mut owner = PlatformSettings::default();
        owner.limits.max_sandboxes_per_user = limit;
        let error = owner.validate().unwrap_err().to_string();
        assert!(error.contains("limits.max_sandboxes_per_user"), "{error}");
        assert!(error.contains("65535"), "{error}");

        let mut visitor = PlatformSettings::default();
        visitor.limits.visitor_max_sandboxes = limit;
        let error = visitor.validate().unwrap_err().to_string();
        assert!(error.contains("limits.visitor_max_sandboxes"), "{error}");
        assert!(error.contains("65535"), "{error}");
    }
    for launches in [0, MAX_SANDBOX_LIMIT, MAX_SANDBOX_LIMIT + 1, u32::MAX] {
        let mut settings = PlatformSettings::default();
        settings.limits.visitor_max_launches_per_day = launches;
        assert!(settings.validate().is_ok(), "refused launches={launches}");
    }
}
