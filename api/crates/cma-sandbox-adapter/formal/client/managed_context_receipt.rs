use cma_sandbox_adapter::managed_context_receipt_policy::{receipt_fields, ManagedContextReceiptFields};
use vstd::prelude::*;

verus! {
pub fn check_managed_context_receipt_fields(
    handle: &str, sandbox: &str, generation: u64, home: &str, boot: &str, path: &str,
    session: &str, sequence: u64,
) {
    let actual = receipt_fields(ManagedContextReceiptFields {
        handle, sandbox, generation, home, boot, path, session, sequence,
    });
    assert((actual.1@, actual.2@, actual.3, actual.4@, actual.5@) == (handle@, sandbox@, generation, home@, boot@));
    assert((actual.6@, actual.7@, actual.8) == (path@, session@, sequence));
    let literal = receipt_fields(ManagedContextReceiptFields {
        handle: "h", sandbox: "s", generation: 5, home: "home", boot: "boot",
        path: "p", session: "session", sequence: 8,
    });
    assert((literal.0@, literal.1@, literal.2@, literal.3, literal.4@, literal.5@, literal.6@, literal.7@, literal.8) == ("managed-context-v1"@, "h"@, "s"@, 5, "home"@, "boot"@, "p"@, "session"@, 8)); // checks managed_context_receipt_fields_rule with check_managed_context_receipt_fields in managed_context_receipt::context_receipt_preserves_original_wire_bytes
}
}
