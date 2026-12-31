verus! {
pub open spec fn guidance_instruction_update_rule<T>(instructions: Option<&str>, previous: Option<T>, result: InstructionUpdate<'_, T>) -> bool {
    match result {
        InstructionUpdate::Keep(original) => instructions is None && original == previous,
        InstructionUpdate::Existing(managed, original) => instructions == Some(managed) && previous == Some(original),
        InstructionUpdate::New(managed) => instructions == Some(managed) && previous is None,
    }
}
}
