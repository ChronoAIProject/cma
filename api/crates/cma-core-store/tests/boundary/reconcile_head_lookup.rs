use cma_core_store::agent_commands::reconcile_head_lookup::{reconcile_head_lookup, HeadLookup};
use layer2_core::sandbox::agent_io::MAX_COMMAND_RECONCILE_HEADS;

#[test]
fn reconcile_head_lookup_preserves_empty_and_cap() {
    let cap = MAX_COMMAND_RECONCILE_HEADS;
    assert_eq!(reconcile_head_lookup(0, cap), HeadLookup::Empty);
    assert_eq!(reconcile_head_lookup(1, cap), HeadLookup::Read);
    assert_eq!(reconcile_head_lookup(50, cap), HeadLookup::Read);
    assert_eq!(reconcile_head_lookup(51, cap), HeadLookup::Reject);
    assert_eq!(reconcile_head_lookup(0, 0), HeadLookup::Empty);
    assert_eq!(reconcile_head_lookup(1, 0), HeadLookup::Reject);
    assert_eq!(reconcile_head_lookup(usize::MAX, cap), HeadLookup::Reject);
}
