use cma_operation_runner::fenced_timeout::revive_caller_rules::{
    scoped_reaches_result, service_texts, texts_of,
};
use cma_operation_runner::fenced_timeout::revive_request_rules::{
    one_canonical_reaches_answer, revive_successor_request,
};
use vstd::prelude::*;

verus! {

pub fn successor_selects_the_scope_and_preserves_the_full_source() {
    let source = (3u64, 17u64, 23u64, 41u64);
    let scoped = revive_successor_request(
        source,
        9,
        Some(&[]),
        || -> (value: Vec<String>) requires false ensures value@.len() == 1 { Vec::new() },
    );

    let fallback = || -> (value: Vec<String>) ensures value@ == Seq::<String>::empty() {
        Vec::new()
    };
    let empty = Vec::<String>::new();
    proof {
        assert(fallback.ensures((), empty));
        assert(one_canonical_reaches_answer(fallback));
    }
    let legacy = revive_successor_request(source, 12, None, fallback);
    proof {
        reveal_with_fuel(service_texts, 1);
        reveal_with_fuel(texts_of, 2);
        reveal_with_fuel(scoped_reaches_result, 1);
    }
    assert(scoped.request == source && scoped.generation == 9 && scoped.reaches@.len() == 0 && legacy.request == source && legacy.generation == 12 && legacy.reaches@.len() == 0); // checks revive_successor_request_rule with revive_request_client::successor_selects_the_scope_and_preserves_the_full_source in fenced_timeout::revive_request_rules::successor_keeps_the_full_request
}

}
