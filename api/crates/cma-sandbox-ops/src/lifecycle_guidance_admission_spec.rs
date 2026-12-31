verus! {
pub open spec fn guidance_instruction_update_rule<T>(instructions: Option<&str>, previous: Option<T>, result: Option<(&str, Option<T>)>) -> bool {
    match result {
        Some((managed, original)) => instructions == Some(managed) && original == previous,
        None => instructions is None,
    }
}
}
