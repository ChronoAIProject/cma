use cma_runtime::workspace_removal_pending_rules::*;

#[test]
fn pending_removal_contract() {
    let ids: [&[u8]; 2] = [b"slot-a", b"slot-b"];
    assert!(pending_removal_inventory(2, &ids, &ids));
    assert!(!pending_removal_inventory(3, &ids, &ids));
    assert!(!pending_removal_inventory(2, &ids, &[b"slot-a", b"slot-c"]));
    assert_eq!(pending_removal_receipt(b"remove", b"remove", 0, "slot-a"), Ok("slot-a"));
    assert_eq!(pending_removal_receipt(b"remove", b"remove", 1, "slot-a"), Err(()));
    assert_eq!(pending_removal_receipt(b"foreign", b"remove", 0, "slot-a"), Err(()));
    assert_eq!(pending_removal_confirm(Some("slot-a")), Ok("slot-a"));
    assert_eq!(pending_removal_confirm::<&str>(None), Err(()));
    assert_eq!(pending_removal_publish(0, "remove"), Ok("remove"));
    assert_eq!(pending_removal_publish(1, "remove"), Err(()));
}
