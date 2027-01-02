use super::*;
use crate::measured_discovery_plan::DiscoveryWrite;

#[test]
fn measured_discovery_keeps_the_authority_and_write_order() {
    assert_eq!(discovery_minute(61), Some(120));
    assert_eq!(discovery_minute(u64::MAX), None);
    assert!(discovery_authority_matches("scope", "issuer", "scope", "issuer", 60));
    assert!(!discovery_authority_matches("scope", "issuer", "scope", "issuer", 61));
    assert!(!discovery_issuer_matches("owner", "other-owner"));
    assert!(matches!(discovery_action(false, 120, 150),
        Some(DiscoveryAction::Create { minute: 180, writes: [DiscoveryWrite::Stream, DiscoveryWrite::DeliveryIndex] })));
    assert!(matches!(discovery_action(true, 0, u64::MAX), Some(DiscoveryAction::Present)));
    assert!(discovery_action(false, 0, u64::MAX).is_none());
    assert_eq!(discovery_resume(31, Some("previous".into())), None);
    assert_eq!(discovery_resume(32, Some("previous".into())), Some("previous".into()));
    assert_eq!(measured_schedule_cursor(&[]), None);
    assert_eq!(measured_schedule_cursor(&["first".into(), "last".into()]), Some("last"));
}
