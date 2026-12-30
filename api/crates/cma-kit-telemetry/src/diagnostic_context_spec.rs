verus! {

pub open spec fn scoped_context_rule<T, E>(observed: Result<T, E>, result: Option<T>) -> bool {
    &&& (result is Some) <==> (observed is Ok)
    &&& (result is Some ==> result->Some_0 == observed->Ok_0)
}

}
