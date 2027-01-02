verus! {

pub open spec fn texts_of(items: Seq<String>) -> Seq<Seq<char>>
    decreases items.len(),
{
    if items.len() == 0 {
        Seq::empty()
    } else {
        texts_of(items.drop_last()) + seq![items.last()@]
    }
}

pub open spec fn service_texts(services: Seq<ServiceId>) -> Seq<Seq<char>>
    decreases services.len(),
{
    if services.len() == 0 {
        Seq::empty()
    } else {
        service_texts(services.drop_last()) + seq![services.last().0@]
    }
}

pub open spec fn scoped_reaches_result(services: &[ServiceId], result: Vec<String>) -> bool {
    &&& texts_of(result@).len() == service_texts(services@).len()
    &&& texts_of(result@) == service_texts(services@)
}

pub open spec fn retained_successor_bridge_result<Request>(
    request: Request,
    generation: u64,
    reaches: Seq<String>,
    result: RetainedSuccessor<Request>,
) -> bool {
    &&& result.request == request
    &&& result.generation == generation
    &&& result.reaches@ == reaches
}

pub proof fn texts_append(before: Seq<String>, after: Seq<String>)
    requires
        after.drop_last() == before,
        after.len() == before.len() + 1,
    ensures
        texts_of(after) == texts_of(before) + seq![after.last()@],
{
    reveal_with_fuel(texts_of, 1);
}

pub proof fn service_texts_extend(items: Seq<ServiceId>, id: ServiceId)
    ensures
        service_texts(items.push(id)) == service_texts(items) + seq![id.0@],
{
    reveal_with_fuel(service_texts, 1);
    assert(items.push(id).drop_last() =~= items);
    assert(items.push(id).last() == id);
}

}
