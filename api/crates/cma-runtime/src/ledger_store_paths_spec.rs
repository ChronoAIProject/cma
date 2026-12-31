verus! {

pub open spec fn store_preparation_rule(create: bool, plan: (&str, usize, bool)) -> bool {
    &&& (plan.2 <==> create)
    &&& (create ==> plan.1 == 1 && plan.0@ =~= "create_store"@)
    &&& (!create ==> plan.1 == 0 && plan.0@ =~= "open_existing_store"@)
}

pub open spec fn storage_reserve_rule(length: u64, blocks: u64, reserve: Option<u64>) -> bool {
    let allocated = blocks as int * 512;
    &&& (reserve == Some(0u64) <==> length == 0)
    &&& (reserve == Some(16_777_216u64) <==> length == 16_777_216 && 16_777_216 <= allocated <= u64::MAX)
    &&& (reserve.is_none() <==> length != 0
        && !(length == 16_777_216 && 16_777_216 <= allocated <= u64::MAX))
}

pub open spec fn storage_reserve_full_rule(remaining: u64) -> bool {
    remaining == 16_777_216
}

pub open spec fn storage_reserve_write_rule(plan: ([u8; 64 * 1024], u64)) -> bool {
    &&& plan.0@.len() == 65_536
    &&& plan.1 as int * plan.0@.len() == 16_777_216
    &&& forall |index: int| 0 <= index < plan.0@.len() ==> #[trigger] plan.0@[index] == 0xa5
}

}
