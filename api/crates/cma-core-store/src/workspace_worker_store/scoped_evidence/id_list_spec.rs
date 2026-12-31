verus! {

pub open spec fn decoded_ids_rule<T>(stored: Option<&[Option<T>]>, decoded: Option<Vec<T>>) -> bool {
    match decoded {
        Some(ids) => stored is Some && ids@.len() == stored->0@.len()
            && forall|i: int| 0 <= i < ids@.len() ==> #[trigger] stored->0@[i] == Some(ids@[i]),
        None => stored is None || exists|i: int| 0 <= i < stored->0@.len() && #[trigger] stored->0@[i] is None,
    }
}

} // verus!
