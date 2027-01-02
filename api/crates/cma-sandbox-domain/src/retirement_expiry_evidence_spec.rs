verus! {

pub open spec fn expiry_issuance_identity(issuance: ExpiryIssuance<'_>) -> (Seq<char>, Seq<char>, u64) {
    (issuance.operation@, issuance.digest@, issuance.generation)
}

pub open spec fn expiry_key_identity(target: ExpiryTarget<'_>) -> Option<(Seq<char>, Seq<char>)> {
    match target {
        ExpiryTarget::Key { issuer, id } => Some((issuer@, id@)),
        ExpiryTarget::Mint { .. } => None,
    }
}

pub open spec fn valid_expiry_key(targets: Seq<SealedExpiryTarget<'_>>, key: int) -> bool {
    &&& 0 <= key < targets.len()
    &&& targets[key].target is Key
    &&& targets[key].issuance is Some
    &&& forall |i: int| 0 <= i < targets.len() && (#[trigger] targets[i]).target is Key ==> i == key
}

pub open spec fn expiry_target_covered(key: SealedExpiryTarget<'_>, target: SealedExpiryTarget<'_>) -> bool {
    match target.target {
        ExpiryTarget::Key { .. } => true,
        ExpiryTarget::Mint { issuer, operation, digest } => {
            let issuance = key.issuance->Some_0;
            &&& target.issuance is Some
            &&& (issuer@, operation@, digest@) == ((expiry_key_identity(key.target)->Some_0).0, issuance.operation@, issuance.digest@)
            &&& expiry_issuance_identity(target.issuance->Some_0) == expiry_issuance_identity(issuance)
        }
    }
}

pub open spec fn covered_expiry_key_rule(targets: &[SealedExpiryTarget<'_>], result: Option<usize>) -> bool {
    let rows = targets@;
    &&& (result is Some <==> exists |key: int| #[trigger] valid_expiry_key(rows, key)
        && forall |i: int| 0 <= i < rows.len() ==> expiry_target_covered(rows[key], #[trigger] rows[i]))
    &&& (result is Some ==> valid_expiry_key(rows, result->Some_0 as int)
        && forall |i: int| 0 <= i < rows.len() ==> expiry_target_covered(rows[result->Some_0 as int], #[trigger] rows[i]))
}

pub open spec fn expiry_accepted_identity(identity: AcceptedExpiryIdentity<'_>) -> (Seq<char>, Seq<char>, Seq<char>, (Seq<char>, Seq<char>, u64)) {
    (identity.sandbox@, identity.owner@, identity.issuer@, expiry_issuance_identity(identity.issuance))
}

pub open spec fn retirement_expiry_evidence_rule(evidence: RetirementExpiryEvidence<'_>) -> bool {
    match evidence {
        RetirementExpiryEvidence::Accepted { sealed, is_accepted, recorded } => is_accepted && recorded is Some
            && expiry_accepted_identity(sealed) == expiry_accepted_identity(recorded->Some_0),
        RetirementExpiryEvidence::CreatedAt { accepted, material } => material is Some && (material->Some_0)@ == accepted@,
        RetirementExpiryEvidence::Material { generation, qualified_generation, key, material_key, connection, material_connection } => {
            (qualified_generation, material_key@) == (Some(generation), key@)
                && (connection is Some ==> material_connection is Some && (material_connection->Some_0)@ == (connection->Some_0)@)
        }
        RetirementExpiryEvidence::Receipt { key, issuance, receipt_key, receipt_issuance, bound_ms } => {
            &&& bound_ms > 0
            &&& key is Key
            &&& expiry_key_identity(key) == expiry_key_identity(receipt_key)
            &&& expiry_issuance_identity(issuance) == expiry_issuance_identity(receipt_issuance)
        }
    }
}

pub open spec fn covered_retirement_key_rule(
    credential: bool, same_sandbox: bool, covered: bool, targets: &[SealedExpiryTarget<'_>],
    result: Option<usize>,
) -> bool {
    if !(credential && same_sandbox && covered) {
        result.is_none()
    } else if targets@.len() == 1 {
        result == if targets@[0].target is Key { Some(0usize) } else { None }
    } else {
        covered_expiry_key_rule(targets, result)
    }
}

}
