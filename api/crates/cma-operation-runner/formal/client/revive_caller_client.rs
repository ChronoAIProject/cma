use cma_operation_runner::fenced_timeout::revive_caller_rules::{
    retained_successor_bridge, retained_successor_bridge_result, scoped_reaches,
    scoped_reaches_result, service_texts, texts_of, RetainedSuccessor,
};
use cma_types::ServiceId;
use vstd::prelude::*;

verus! {

fn owned(text: &str) -> (owned: String)
    ensures
        owned@ == text@,
{
    let mut owned = String::new();
    owned.push_str(text);
    owned
}

fn service(text: &str) -> (built: ServiceId)
    ensures
        built.0@ == text@,
{
    ServiceId(owned(text))
}

pub fn stored_scope_keeps_duplicates_and_empty_text() {
    proof {
        reveal_strlit("b");
        reveal_strlit("a");
        reveal_strlit("");
    }
    let mut services = Vec::new();
    services.push(service("b"));
    services.push(service("a"));
    services.push(service("b"));
    services.push(service(""));
    let slice = services.as_slice();
    let kept = scoped_reaches(slice);
    let empty = scoped_reaches(&[]);
    proof {
        reveal_with_fuel(service_texts, 5);
        reveal_with_fuel(texts_of, 5);
        reveal_with_fuel(scoped_reaches_result, 1);
        assert(services@.len() == 4);
        assert(services@[0].0@ == "b"@);
        assert(services@[1].0@ == "a"@);
        assert(services@[2].0@ == "b"@);
        assert(services@[3].0@ == ""@);
        assert(services@.drop_last().drop_last().drop_last().last().0@ == "b"@);
        assert(services@.drop_last().drop_last().last().0@ == "a"@);
        assert(services@.drop_last().last().0@ == "b"@);
        assert(services@.last().0@ == ""@);
        assert(service_texts(services@) == seq!["b"@, "a"@, "b"@, ""@]);
        assert(slice@ == services@);
        assert(service_texts(Seq::<ServiceId>::empty()).len() == 0);
    }
    assert(texts_of(kept@) == seq!["b"@, "a"@, "b"@, ""@] && texts_of(empty@).len() == 0); // checks scoped_reaches_result with revive_caller_client::stored_scope_keeps_duplicates_and_empty_text in fenced_timeout::revive_caller_rules::stored_scope_keeps_duplicates_and_empty_text
}

pub fn successor_keeps_the_supplied_request() {
    proof {
        reveal_strlit("request");
        reveal_strlit("scope");
    }
    let request = owned("request");
    let mut reaches = Vec::new();
    reaches.push(owned("scope"));
    let successor: RetainedSuccessor<String> = retained_successor_bridge(request, 9, reaches);
    proof {
        reveal_with_fuel(retained_successor_bridge_result, 1);
    }
    assert(successor.request@ == "request"@ && successor.generation == 9 && successor.reaches@.len() == 1 && successor.reaches@[0]@ == "scope"@); // checks retained_successor_bridge_result with revive_caller_client::successor_keeps_the_supplied_request in fenced_timeout::revive_caller_rules::successor_keeps_the_supplied_request
}

}
