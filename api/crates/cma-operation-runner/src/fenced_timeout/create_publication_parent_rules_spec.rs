verus! {

#[verifier::prophetic]
pub open spec fn create_publication_parent_one_answer<'a, R, P, F: FnOnce(&'a P, &'a P) -> bool>(
    observation: CreatePublicationParent<'a, R, P>, same: F,
) -> bool {
    observation matches CreatePublicationParent::Decoded { original, retained } ==> {
        &&& same.requires((original, retained))
        &&& exists |answer: bool| #[trigger] same.ensures((original, retained), answer)
        &&& forall |left: bool, right: bool|
            #[trigger] same.ensures((original, retained), left)
                && #[trigger] same.ensures((original, retained), right) ==> left == right
    }
}

#[verifier::prophetic]
pub open spec fn create_publication_parent_result<'a, R, P, F: FnOnce(&'a P, &'a P) -> bool>(
    observation: CreatePublicationParent<'a, R, P>, same: F, step: CreatePublicationParentStep<R>,
) -> bool {
    match observation {
        CreatePublicationParent::Written { write, snapshot } => {
            &&& (!(write is Applied) ==> step == CreatePublicationParentStep::Return(write))
            &&& (write is Applied && snapshot is None ==> step is Conflict)
            &&& (snapshot matches Some(row) ==> (write is Applied ==> step == CreatePublicationParentStep::Decode(row)))
        },
        CreatePublicationParent::Decoded { original, retained } => {
            let exact = exists |answer: bool| #[trigger] same.ensures((original, retained), answer) && answer;
            &&& (step is Publish || step is Conflict)
            &&& (step is Publish <==> exact)
        },
    }
}

}
