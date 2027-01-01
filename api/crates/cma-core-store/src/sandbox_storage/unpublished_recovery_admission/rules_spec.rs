verus! {

pub open spec fn recovery_evidence_rule<T, C>(
    runtime: Option<T>, claim: Option<C>, generation: Option<u64>, evidence: Option<RecoveryEvidence<T, C>>,
) -> bool {
    &&& evidence is Some <==> runtime is Some && claim is Some && generation is Some
    &&& evidence matches Some(found) ==> {
        &&& runtime == Some(found.runtime)
        &&& claim == Some(found.claim)
        &&& generation == Some(found.generation)
    }
}

pub open spec fn recovery_parent_rule<L>(
    id: &str, status: &str, predecessor: L, revision: i64, last_seq: i64, lease_until_ms: i64, parent: RecoveryParent<'_, L>,
) -> bool {
    &&& (parent.id@, parent.status@) == (id@, status@)
    &&& parent.predecessor == predecessor
    &&& (parent.revision, parent.last_seq) == (revision, last_seq)
    &&& parent.before_ms == lease_until_ms
}

pub open spec fn recovery_clock_source_rule<T>(shard: u16, owner: Option<T>, result: Option<(u16, T)>) -> bool {
    match owner {
        Some(member) => result == Some((shard, member)),
        None => result is None,
    }
}

}
