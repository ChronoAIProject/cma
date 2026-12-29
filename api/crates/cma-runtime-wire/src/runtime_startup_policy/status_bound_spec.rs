verus! {

pub open spec fn runtime_startup_status_size_rule(bytes: usize) -> bool {
    bytes < 32_769
}

}
