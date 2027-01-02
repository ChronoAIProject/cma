use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn failed_linked_scan_rule(
    enabled: bool, epoch: &str, after: Option<&str>, query: Option<FailedLinkedScan>,
) -> bool {
    &&& (query is Some) == enabled
    &&& query matches Some(scan) ==> {
        &&& scan.epoch@ == epoch@
        &&& scan.after == after
        &&& scan.after_operator@ == "$gt"@
        &&& scan.id_format@ == "^[0-9a-f]{32}$"@
        &&& scan.status@ == "failed"@
        &&& scan.hint@ == "creation_terminal_recovery"@
        &&& scan.projection@[0]@ == "_id"@
        &&& scan.projection@[1]@ == "owner"@
        &&& scan.projection@[2]@ == "creation_fence"@
        &&& scan.sort@ == "_id"@
        &&& scan.limit == 32
    }
}

pub open spec fn expired_unlinked_scan_rule(
    enabled: bool, deployment: &str, epoch: &str, query: Option<ExpiredUnlinkedScan>,
) -> bool {
    &&& (query is Some) == enabled
    &&& query matches Some(scan) ==> {
        &&& (scan.deployment@, scan.epoch@) == (deployment@, epoch@)
        &&& (scan.id_format@, scan.generation_format@) == ("^[0-9a-f]{64}$"@, "^[0-9a-f]{32}$"@)
        &&& scan.state@ == "pending"@
        &&& (scan.operations@[0]@, scan.operations@[1]@) == ("sandbox"@, "agent_bootstrap"@)
        &&& (scan.deadline.0@, scan.deadline.1@, scan.deadline.2@) == ("$lte"@, "$lease_until"@, "$$NOW"@)
        &&& (scan.projection@[0]@, scan.projection@[1]@, scan.projection@[2]@, scan.projection@[3]@)
             == ("_id"@, "owner"@, "identity"@, "generation"@)
        &&& (scan.sort@[0]@, scan.sort@[1]@) == ("lease_until"@, "_id"@)
        &&& scan.limit == 32
    }
}

pub open spec fn creation_expiry_coordinates_rule(
    owner: &str, identity: Seq<u8>, generation: Seq<u8>, valid: bool,
) -> bool {
    valid <==> {
        &&& owner@.len() != 0
        &&& crate::rules::lower_hex_rule(identity, true)
        &&& generation.len() == 32
        &&& forall |i: int| 0 <= i < generation.len() ==> crate::rules::lower_hex_digit(#[trigger] generation[i])
    }
}

pub open spec fn failed_creation_evidence_rule(
    owner: &str, record: Seq<u8>, generation: Seq<u8>, expected: &str, stored: &str, valid: bool,
) -> bool {
    valid <==> (expected@ == stored@ && creation_expiry_coordinates_rule(owner, record, generation, true))
}

pub open spec fn expired_creation_identity_rule(
    id: Option<&str>, owner: Option<&str>, identity: Option<&str>, generation: Option<&str>,
    selected: Option<ExpiredIdentity>,
) -> bool {
    &&& (selected is Some) <==> {
        &&& id is Some
        &&& owner is Some
        &&& identity is Some
        &&& generation is Some
        &&& creation_expiry_coordinates_rule(owner.unwrap(), identity.unwrap().spec_bytes(), generation.unwrap().spec_bytes(), true)
    }
    &&& selected matches Some(row) ==> {
        &&& id == Some(row.id)
        &&& owner == Some(row.owner)
        &&& identity == Some(row.identity)
        &&& generation == Some(row.generation)
    }
}

pub open spec fn failed_creation_scan_complete_rule(rows: i64, reset: bool) -> bool {
    reset == (rows < 32)
}

pub open spec fn expired_creation_settled_rule(count: u64, settled: bool) -> bool {
    settled == (count == 1)
}

}
