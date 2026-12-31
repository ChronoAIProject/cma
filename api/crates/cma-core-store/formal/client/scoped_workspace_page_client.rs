use cma_core_store::workspace_worker_store::scoped_evidence::discovery::scoped_page;
use cma_sandbox_domain::placement::{ScopedCursor, WorkScope};
use vstd::prelude::*;

verus! {

pub fn real_cursor_and_exact_page_limit_precede_protocol() {
    let current = WorkScope {
        member_instance_id: "worker", protocol: 1, buckets: &[9u16], placement_revision: 7,
    };
    let incompatible = WorkScope {
        member_instance_id: "worker", protocol: 2, buckets: &[9u16], placement_revision: 7,
    };
    let idle = WorkScope {
        member_instance_id: "worker", protocol: 1, buckets: &[], placement_revision: 7,
    };
    let cursor = ScopedCursor { placement_revision: 7, after: "workspace" };
    let stale = ScopedCursor { placement_revision: 6, after: "workspace" };
    let at_bound = scoped_page(&current, Some(&cursor), 200);
    let over_bound = scoped_page(&current, Some(&cursor), 201);
    let wrong_cursor = scoped_page(&incompatible, Some(&stale), 1);
    let wrong_protocol = scoped_page(&incompatible, Some(&cursor), 1);
    let empty_scope = scoped_page(&idle, None::<&ScopedCursor<&str>>, 1);
    assert(at_bound is Read && over_bound is Invalid && wrong_cursor is Invalid && wrong_protocol is Conflict && empty_scope is Empty); // checks scoped_workspace_page with scoped_workspace_page_client::real_cursor_and_exact_page_limit_precede_protocol in workspace_scoped_evidence::discovery_preserves_cursor_identity_and_protocol
}

}
