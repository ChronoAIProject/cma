use cma_sandbox_adapter::hosted_acp_socket_policy::*;

#[test]
fn original_socket_custody_routes() {
    assert_eq!(write_scope_route(None), WriteScopeRoute::Missing);
    assert_eq!(write_scope_route(Some(false)), WriteScopeRoute::Foreign);
    assert_eq!(write_scope_route(Some(true)), WriteScopeRoute::Owned);
    for admitted in [false, true] {
        for charged in [false, true] {
            for owned in [None, Some(false), Some(true)] {
                let expected = match (admitted, charged, owned) {
                    (false, false, _) | (true, true, Some(true)) => true,
                    _ => false,
                };
                assert_eq!(outgoing_socket_matches(admitted, charged, owned), expected);
            }
        }
    }
    assert!(socket_frame_owned(true));
    assert!(!socket_frame_owned(false));
}
