verus! {

pub open spec fn lease_fences_match(next: u64, result: Option<LeaseFences>) -> bool {
    &&& (result.is_some() <==> next <= i64::MAX)
    &&& (result.is_some() ==> {
        let fences = result.unwrap();
        fences.staged as int == next && fences.previous as int + 1 == next
    })
}

}
