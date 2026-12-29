use cma_kit_mongo::readiness::{classify, Readiness};

#[test]
fn readiness_requires_a_fresh_successful_observation() {
    let limit = 5_000_000_000u128;
    assert_eq!(classify::<&str>(None, limit), Readiness::Pending);
    assert_eq!(
        classify(Some((limit - 1, None::<&str>)), limit),
        Readiness::Ready
    );
    assert_eq!(
        classify(Some((limit, None::<&str>)), limit),
        Readiness::Stale
    );
    assert_eq!(
        classify(Some((limit, Some("deadline"))), limit),
        Readiness::Stale
    );
    assert_eq!(
        classify(Some((1, Some("unavailable"))), limit),
        Readiness::Failed("unavailable")
    );
}
