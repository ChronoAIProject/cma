verus! {

pub open spec fn artifact_key_prefix(key: Seq<u8>, end: int) -> bool {
    forall|index: int| 0 <= index < end ==> 32 <= #[trigger] key[index] && key[index] != 127
}

pub open spec fn artifact_publication_key_result(key: Seq<u8>, result: bool) -> bool {
    result == (1 <= key.len() <= 255 && artifact_key_prefix(key, key.len() as int))
}

pub open spec fn artifact_capacity_result(count: u64, result: bool) -> bool {
    result == (count < 256)
}

pub open spec fn artifact_capacity_step_result(
    agent: &str,
    retained_agent: &str,
    count: u64,
    result: Option<u64>,
) -> bool {
    let next = count as int + if agent@ == retained_agent@ { 1int } else { 0int };
    &&& (result is Some) == (next < 256)
    &&& result is Some ==> result->Some_0 as int == next
}

}
