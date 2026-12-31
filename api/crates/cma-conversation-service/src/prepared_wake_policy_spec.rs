verus! {

pub open spec fn prepared_handoff_available_rule(held: usize, available: bool) -> bool {
    available <==> held < 1024
}

pub open spec fn prepared_bucket_owned_rule(owned: &[u16], bucket: u16, retain: bool) -> bool {
    retain <==> exists|i: int| 0 <= i < owned@.len() && #[trigger] owned@[i] == bucket
}

}
