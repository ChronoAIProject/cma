use cma_sandbox_adapter::native_connection_retry::permits_retry_clone;

#[test]
fn native_clone_admission_preserves_the_marked_and_write_boundaries() {
    let pool = "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/sandboxclaims/a";
    for (marked, method, path, expected) in [
        (true, "GET", "/", false),
        (false, "GET", "/", true),
        (false, "POST", pool, false),
        (false, "GET", pool, true),
        (true, "POST", pool, false),
    ] {
        assert_eq!(permits_retry_clone(marked, method, path), expected);
    }
}
