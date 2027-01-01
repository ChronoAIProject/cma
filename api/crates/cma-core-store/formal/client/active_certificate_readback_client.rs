use cma_core_store::agent_log_segments::active_proof::readback::{
    compare_heads, predecessor, HeadReadback, Predecessor,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

fn readback_binds_the_stored_head_to_every_captured_coordinate() {
    proof {
        reveal_strlit("agt_readback");
        reveal_strlit("inc_readback");
        reveal_strlit("generation");
        reveal_strlit("migration");
        reveal_strlit("reader");
    }
    let predecessor = [51u8];
    let current = compare_heads(
        "agt_readback",
        HeadReadback {
            owner: "agt_readback", incarnation: "inc_readback", evidence_generation: "generation",
            migration_id: "migration", required_reader: "reader", coordinates: [3; 11],
            predecessor: Predecessor::Tagged(0, 0, &predecessor),
        },
        HeadReadback {
            owner: "agt_readback", incarnation: "inc_readback", evidence_generation: "generation",
            migration_id: "migration", required_reader: "reader", coordinates: [3; 11],
            predecessor: Predecessor::Tagged(0, 0, &predecessor),
        },
    );
    let other_tag = compare_heads(
        "agt_readback",
        HeadReadback {
            owner: "agt_readback", incarnation: "inc_readback", evidence_generation: "generation",
            migration_id: "migration", required_reader: "reader", coordinates: [3; 11],
            predecessor: Predecessor::Tagged(0, 0, &predecessor),
        },
        HeadReadback {
            owner: "agt_readback", incarnation: "inc_readback", evidence_generation: "generation",
            migration_id: "migration", required_reader: "reader", coordinates: [3; 11],
            predecessor: Predecessor::Tagged(1, 0, &predecessor),
        },
    );
    assert(current == (true, true) && other_tag == (true, false)); // checks active_certificate_head_readback_rule with readback_binds_the_stored_head_to_every_captured_coordinate in active_certificate_readback::readback_distinguishes_the_exact_head_from_stale_or_foreign_evidence
}

fn a_predecessor_keeps_its_subtype_family(bytes: &[u8]) {
    let generic = predecessor(Some((false, false, 0, bytes)));
    let user_defined = predecessor(Some((true, false, 128, bytes)));
    let reserved = predecessor(Some((false, true, 9, bytes)));
    let absent = predecessor(None);
    let ghost plain = generic matches Predecessor::Tagged(0, 0, kept) && kept@ == bytes@;
    let ghost user = user_defined matches Predecessor::Tagged(1, 128, kept) && kept@ == bytes@;
    let ghost held = reserved matches Predecessor::Tagged(2, 9, kept) && kept@ == bytes@;
    assert(plain && user && held && absent is Absent); // checks active_certificate_predecessor_rule with a_predecessor_keeps_its_subtype_family in active_certificate_readback::readback_distinguishes_the_exact_head_from_stale_or_foreign_evidence
}

}
