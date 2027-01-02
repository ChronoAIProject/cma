//! Present-scope copy and the retained successor bridge.
//!
//! An absent scope stays with the caller. A present scope is copied in stored
//! order. The bridge carries the supplied request unchanged, with the admitted
//! generation and reaches.

use cma_types::ServiceId;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_caller_rules_spec.rs");

/// The supplied request, the admitted generation, and the reach strings.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedSuccessor<Request> {
    pub request: Request,
    pub generation: u64,
    pub reaches: Vec<String>,
}

// Rule — Copy a present scope's services in stored order, including duplicates and empty text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_reaches_result(services, result)))]
pub fn scoped_reaches(services: &[ServiceId]) -> Vec<String> {
    let mut reaches: Vec<String> = Vec::new();
    let mut index: usize = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= services.len(),
            texts_of(reaches@) == service_texts(services@.take(index as int)),
        decreases services.len() - index,
    ))]
    while index < services.len() {
        let mut owned = String::new();
        let text = services[index].as_str();
        owned.push_str(text);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(text@ == services@[index as int].0@);
            assert(owned@ == text@);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost previous = reaches@;
            let ghost start = index as int;
            let ghost copied = owned@;
        }
        reaches.push(owned);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let ghost end = start + 1;
            assert(reaches@.drop_last() =~= previous);
            assert(reaches@.len() == previous.len() + 1);
            assert(reaches@.last()@ == copied);
            texts_append(previous, reaches@);
            assert(services@.take(end) =~= services@.take(start).push(services@[start]));
            service_texts_extend(services@.take(start), services@[start]);
            assert(texts_of(reaches@) == service_texts(services@.take(end)));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(services@.take(services.len() as int) =~= services@);
    }
    reaches
}

// Rule — Carry the supplied request unchanged, with the admitted generation and the supplied reaches.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_successor_bridge_result(request, generation, reaches@, result),
))]
pub fn retained_successor_bridge<Request>(
    request: Request,
    generation: u64,
    reaches: Vec<String>,
) -> RetainedSuccessor<Request> {
    RetainedSuccessor {
        request,
        generation,
        reaches,
    }
}
