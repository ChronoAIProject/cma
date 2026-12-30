verus! {
    pub open spec fn signed_fits(input: u64, result: Option<i64>) -> bool {
        match result {
            Some(value) => value as int == input as int,
            None => input as int > i64::MAX as int,
        }
    }

    pub open spec fn unsigned_fits(input: i64, result: Option<u64>) -> bool {
        match result {
            Some(value) => value as int == input as int,
            None => input < 0,
        }
    }
}
