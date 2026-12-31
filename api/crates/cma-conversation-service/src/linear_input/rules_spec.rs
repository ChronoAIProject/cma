verus! {

pub open spec fn linear_metadata_rule(pairs: &[(usize, usize)], result: bool) -> bool {
    result <==> pairs@.len() <= 16 && forall|i: int| 0 <= i < pairs@.len()
        ==> (#[trigger] pairs@[i]).0 <= 64 && pairs@[i].1 <= 512
}

pub open spec fn linear_predecessor_rule(latest: Option<u64>, previous: Option<u64>, result: bool) -> bool {
    result == (latest == previous)
}

}
