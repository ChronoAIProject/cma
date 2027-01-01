use cma_sandbox_adapter::native_home_origin_policy::*;

#[test]
fn home_origin_authority_requires_every_coordinate() {
    let mut observed = HomeOriginCoordinates {
        claim_name: "scoped",
        resource_version: "9",
        pool_digest: "original-digest",
        pool_name: "original-pool",
        template_name: "original-template",
    };
    let expected = (
        "legacy",
        "scoped",
        "original-digest",
        "original-pool",
        "original-template",
    );
    assert!(home_origin_coordinates_match(&observed, expected));
    observed.claim_name = "legacy";
    assert!(home_origin_coordinates_match(&observed, expected));
    observed.claim_name = "unrelated";
    assert!(!home_origin_coordinates_match(&observed, expected));
    assert!(home_origin_authority_matches(true, true, true, true, true));
    for bad in 0..5 {
        let mut values = [true; 5];
        values[bad] = false;
        let [request, coordinates, claim, sandbox, pvc] = values;
        assert!(!home_origin_authority_matches(
            request,
            coordinates,
            claim,
            sandbox,
            pvc
        ));
    }
}
