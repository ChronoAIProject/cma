use std::time::{Duration, SystemTime};

use cma_platform::model_catalogue::credential_policy::{
    catalogue_credential_expiry, catalogue_service, CatalogueExpiryError,
};
use cma_types::ServiceId;

#[test]
fn catalogue_service_prefers_public_then_legacy_scope() {
    let public = ServiceId("chrono-llm-public".into());
    let legacy = ServiceId("chrono-llm".into());
    let other = ServiceId("chrono-llm-public-preview".into());
    assert_eq!(
        catalogue_service(&[legacy.clone(), other.clone(), public.clone()]),
        Some("chrono-llm-public")
    );
    assert_eq!(
        catalogue_service(&[public, legacy.clone()]),
        Some("chrono-llm-public")
    );
    assert_eq!(
        catalogue_service(&[other.clone(), legacy]),
        Some("chrono-llm")
    );
    assert_eq!(catalogue_service(&[other]), None);
    assert_eq!(catalogue_service(&[]), None);
}

#[test]
fn catalogue_credential_expiry_refuses_at_the_retained_second() {
    const STAMP: &str = "1970-01-01T00:00:10Z";
    let expiry = SystemTime::UNIX_EPOCH + Duration::from_secs(10);
    assert_eq!(
        catalogue_credential_expiry(false, Some("ignored"), || panic!("unexpected clock read")),
        Ok(None)
    );
    for invalid in [None, Some("1970-01-01T00:00:10.500Z")] {
        assert_eq!(
            catalogue_credential_expiry(true, invalid, || panic!("unexpected clock read")),
            Err(CatalogueExpiryError::InvalidEvidence)
        );
    }
    assert_eq!(
        catalogue_credential_expiry(true, Some(STAMP), || {
            SystemTime::UNIX_EPOCH - Duration::from_secs(1)
        }),
        Ok(Some(expiry))
    );
    assert_eq!(
        catalogue_credential_expiry(true, Some(STAMP), || {
            SystemTime::UNIX_EPOCH + Duration::new(9, 999_999_999)
        }),
        Ok(Some(expiry))
    );
    assert_eq!(
        catalogue_credential_expiry(true, Some(STAMP), || {
            SystemTime::UNIX_EPOCH + Duration::from_secs(10)
        }),
        Err(CatalogueExpiryError::Expired)
    );
    assert_eq!(
        catalogue_credential_expiry(true, Some(STAMP), || {
            SystemTime::UNIX_EPOCH + Duration::new(10, 1)
        }),
        Err(CatalogueExpiryError::Expired)
    );
}
