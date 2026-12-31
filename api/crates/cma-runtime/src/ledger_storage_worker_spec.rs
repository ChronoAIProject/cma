use crate::enforcement::same_bytes;

verus! {

pub open spec fn worker_reclaim_rule<Identity>(
    identity: Option<Identity>, changes: u64, last: u64, eligible: Option<Identity>,
) -> bool {
    &&& (eligible.is_some() <==> identity.is_some() && changes as int >= last as int + 256)
    &&& (eligible.is_some() ==> eligible == identity)
}

pub open spec fn worker_reserve_rule(code: Option<&[u8]>, release: bool) -> bool {
    release <==> (code.is_some() && same_bytes(code.unwrap()@, b"mutation_ledger_storage_hold"@))
}

pub open spec fn reserve_target_rule<Native, Anchored>(
    path: Native, anchor: Option<Anchored>, target: ReserveTarget<Native, Anchored>,
) -> bool {
    &&& (target is Anchored <==> anchor.is_some())
    &&& (target is Anchored ==> target == ReserveTarget::Anchored(anchor.unwrap()))
    &&& (target is Native ==> target == ReserveTarget::Native(path))
}

}
