//! Build-owned validation policy for profile drafts and publication.

use std::sync::Arc;

use crate::profiles::{ProfileCapacityBounds, PublicValueScanner};
use crate::secret_scanner::GitleaksScanner;

/// Resource range accepted by this deployment's supported sandbox provider.
/// The default profile reservation sits within this range, but does not define
/// it; changing the reservation must not silently widen publication policy.
const PROFILE_CAPACITY_BOUNDS: ProfileCapacityBounds = ProfileCapacityBounds {
    min_cpu_millis: 100,
    max_cpu_millis: 8_000,
    min_memory_mib: 128,
    max_memory_mib: 16_384,
};

/// Return the deployment's capacity bounds and the production secret scanner.
// formal: no decision — Return the fixed deployment policy and construct its scanner.
pub fn profile_route_policy() -> (ProfileCapacityBounds, Arc<dyn PublicValueScanner>) {
    (
        PROFILE_CAPACITY_BOUNDS,
        Arc::new(GitleaksScanner::production()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_policy_is_bounded_and_never_disables_secret_detection() {
        let (bounds, scanner) = profile_route_policy();
        assert_eq!(bounds.min_cpu_millis, 100);
        assert_eq!(bounds.max_cpu_millis, 8_000);
        assert_eq!(bounds.min_memory_mib, 128);
        assert_eq!(bounds.max_memory_mib, 16_384);
        assert!(format!("{:?}", scanner).contains("GitleaksScanner"));
    }
}
