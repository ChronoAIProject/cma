use vstd::std_specs::iter::IteratorSpec;

verus! {

pub open spec fn provider_declared_length_rule(length: Option<u64>, allowed: bool) -> bool {
    allowed <==> (length is None || length->Some_0 <= 4_194_304u64)
}

pub open spec fn provider_body_chunk_rule(held: usize, additional: usize, allowed: bool) -> bool {
    allowed <==> (held as int + additional as int <= 4_194_304)
}

pub open spec fn provider_http_status_rule(code: u16, successful: bool) -> bool {
    successful <==> (200 <= code <= 299)
}

pub open spec fn provider_http_delete_rule(code: u16, complete: bool) -> bool {
    complete <==> (200 <= code <= 299 || code == 404)
}

pub open spec fn provider_page_action_rule(
    current: u32, maximum: u32, advertised: Option<(bool, u32)>, result: ProviderPageAction,
) -> bool {
    let has_next = advertised is Some && advertised->Some_0.0;
    &&& (result is Complete) <==> !has_next
    &&& (result is Continue) <==> (has_next && current != maximum)
    &&& (result is Incomplete) <==> (has_next && current == maximum)
    &&& result is Incomplete ==> result == ProviderPageAction::Incomplete {
        pages: current,
        page_size: advertised->Some_0.1,
    }
}

pub open spec fn provider_detail_prefix_rule(body: Seq<char>, prefix: Seq<char>, suffix: &str) -> bool {
    let end = if body.len() > 300 { 300 } else { body.len() as int };
    &&& prefix == body.take(end)
    &&& suffix@ == if body.len() > 300 { "..."@ } else { ""@ }
}

}
