use cma_sandbox_adapter::{
    create_allocation_rules::create_finality_identity_matches,
    home_export_job_shape::ExportShapeField::{Presence, Text, Unsigned},
};
use vstd::prelude::*;

verus! {

pub fn check_create_finality_identity() {
    let captured = [Text("allocation"), Unsigned(7), Presence(true), Text("runtime")];
    let matching = [Text("allocation"), Unsigned(7), Presence(true), Text("runtime")];
    let newer = [Text("allocation"), Unsigned(8), Presence(true), Text("runtime")];
    let absent = [Text("allocation"), Unsigned(7), Presence(false)];
    let other = [Text("allocation"), Unsigned(7), Presence(true), Text("another")];
    let accepted = create_finality_identity_matches(&captured, &matching);
    let changed = create_finality_identity_matches(&captured, &newer);
    let missing = create_finality_identity_matches(&captured, &absent);
    let wrong = create_finality_identity_matches(&captured, &other);
    assert(accepted && !changed && !missing && !wrong); // checks create_finality_identity_rule with create_allocation_client::check_create_finality_identity in create_allocation::tests::finality_matches_exact_rollback_identity
}

}
