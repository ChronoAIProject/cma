verus! {

pub open spec fn slot_authority_result(
    retained: Option<usize>, requested: usize, owns: bool,
) -> bool {
    owns <==> retained == Some(requested)
}

}
