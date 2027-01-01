verus! {

pub open spec fn revival_epoch_rule(stored: Option<i64>, epoch: u64) -> bool {
    match stored {
        Some(value) => epoch as int == if value > 0 { value as int } else { 0 },
        None => epoch == 0,
    }
}

pub open spec fn revival_sequence_rule(stored: Option<i64>, sequence: Option<i64>) -> bool {
    &&& (sequence is Some <==> (stored matches Some(last) && last < i64::MAX))
    &&& (sequence matches Some(next) ==> next as int == stored->0 as int + 1)
}

}
