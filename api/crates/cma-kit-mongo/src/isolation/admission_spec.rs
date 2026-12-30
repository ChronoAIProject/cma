verus! {

pub open spec fn authenticated_account_rule(count: usize, admitted: bool) -> bool {
    admitted == (count == 1)
}

pub open spec fn scoped_collection_rule(
    fields: usize, supplied: Option<&str>, database: &str, collection: Option<&str>,
    result: Option<&str>,
) -> bool {
    result == if fields == 2 && supplied is Some && (supplied->0)@ == database@ {
        collection
    } else {
        None
    }
}

} // verus!
