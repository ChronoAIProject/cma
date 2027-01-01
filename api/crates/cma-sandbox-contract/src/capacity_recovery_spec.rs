verus! {

pub open spec fn recovery_channel_id(observed: Option<&str>, expected: &str) -> bool {
    &&& observed is Some
    &&& observed->Some_0@ == expected@
}

}
