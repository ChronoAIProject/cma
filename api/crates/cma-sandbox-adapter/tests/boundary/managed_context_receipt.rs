use cma_sandbox_adapter::managed_context_receipt::{receipt, ManagedContextReceiptFields};

#[test]
fn context_receipt_preserves_original_wire_bytes() {
    let fields = ManagedContextReceiptFields {
        handle: "runtime\"\\",
        sandbox: "sandbox",
        generation: u64::MAX,
        home: "home",
        boot: "boot",
        path: "AGENTS.md",
        session: "世界\n",
        sequence: 0,
    };
    assert_eq!(
        receipt(fields),
        "f11973006048b71f7eb04ab28ca2791b77e88d4dbdef304df9ceff53366eb66b"
    );
}
