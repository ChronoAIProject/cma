use std::collections::HashSet;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_proof_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseRequest<'a> {
    Use(&'a str),
    FleetExpired,
    CandidateExpired(&'a str),
}

// Rule — Current release requires unused capacity and strict freshness. Fleet and exact candidate expiry have their own scope and capacity conditions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_release_status_rule(remaining, before_deadline, candidate, request, result)))]
pub fn release_status(
    remaining: usize,
    before_deadline: bool,
    candidate: Option<&str>,
    request: ReleaseRequest<'_>,
) -> bool {
    match request {
        ReleaseRequest::Use(id) => {
            crate::rules::proof_current(remaining, before_deadline, candidate, id)
        }
        ReleaseRequest::FleetExpired => crate::rules::fleet_expired(candidate, !before_deadline),
        ReleaseRequest::CandidateExpired(id) => {
            crate::rules::candidate_expired(remaining, candidate, id, !before_deadline)
        }
    }
}

/// Lifetime measured from the start of the provider observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_proof_lifetime_rule(result)))]
pub const fn runtime_proof_lifetime_secs() -> u64 {
    5
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RuntimeProofScope {
    live: HashSet<String>,
    candidate: Option<String>,
}

impl RuntimeProofScope {
    // Rule — A fleet observation protects exactly the Sandbox IDs present in that inventory.
    #[expect(
        clippy::manual_while_let_some,
        reason = "Use an explicit decreasing Vec length in the proof"
    )]
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fleet_runtime_scope_rule(ids, &result), runtime_scope_set_valid(&result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn fleet(ids: Vec<String>) -> Self {
        let mut pending = ids;
        let mut live = HashSet::with_capacity(pending.len());
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                vstd::std_specs::hash::hash_set_inv(&live),
                pending@.len() <= ids@.len(),
                pending@ == ids@.take(pending@.len() as int),
                forall|id: Seq<char>| #[trigger] live.deep_view().contains(id)
                    <==> runtime_scope_contains(ids@, pending@.len() as int, id),
            decreases pending.len(),
        ))]
        while !pending.is_empty() {
            let id = pending.pop().unwrap();
            live.insert(id);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                broadcast use {vstd::std_specs::hash::group_hash_axioms, vstd::set::group_set_lemmas};
                reveal(vstd::laws_eq::obeys_deep_eq);
                assert(vstd::laws_eq::obeys_deep_eq::<String>());
                assert(id == ids@[pending@.len() as int]);
                assert forall|text: Seq<char>| #[trigger] live.deep_view().contains(text)
                    <==> runtime_scope_contains(ids@, pending@.len() as int, text) by {
                    let prior = pending@.len() as int + 1;
                    if runtime_scope_contains(ids@, pending@.len() as int, text) {
                        let witness = choose|witness: int| pending@.len() <= witness < ids@.len()
                            && #[trigger] ids@[witness]@ == text;
                        if witness != pending@.len() {
                            assert(runtime_scope_contains(ids@, prior, text));
                        }
                    }
                    if runtime_scope_contains(ids@, prior, text) {
                        let witness = choose|witness: int| prior <= witness < ids@.len()
                            && #[trigger] ids@[witness]@ == text;
                        assert(witness >= pending@.len());
                    }
                }
            }
        }
        Self {
            live,
            candidate: None,
        }
    }

    // Rule — A candidate proof covers one exact Sandbox, and protects it only when observed present.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures candidate_runtime_scope_rule(id, present, &result), runtime_scope_set_valid(&result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn for_candidate(id: String, present: bool) -> Self {
        let mut live = HashSet::new();
        if present {
            let copy = id.clone();
            live.insert(copy);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                broadcast use {vstd::std_specs::hash::group_hash_axioms, vstd::set::group_set_lemmas};
                reveal(vstd::laws_eq::obeys_deep_eq);
                assert(vstd::laws_eq::obeys_deep_eq::<String>());
                assert(copy@ == id@);
                assert(live.deep_view() =~= Set::empty().insert(id@));
            }
        }
        Self {
            live,
            candidate: Some(id),
        }
    }

    // Rule — Fleet scope allows 32 releases and directed scope allows one.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_release_capacity_rule(self, result)))]
    pub fn release_capacity(&self) -> usize {
        if self.candidate.is_some() {
            1
        } else {
            32
        }
    }

    // Rule — Return the exact recorded candidate identity, or no identity for fleet scope.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_candidate_identity_rule(self, result)))]
    pub fn candidate(&self) -> Option<&str> {
        match self.candidate.as_ref() {
            Some(id) => Some(id.as_str()),
            None => None,
        }
    }

    // Rule — Only a Sandbox ID exactly present in the observed live inventory is protected.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => requires runtime_scope_set_valid(self), ensures runtime_scope_protects_rule(self, id, result)))]
    pub fn protects(&self, id: &str) -> bool {
        let result = self.live.contains(id);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal(runtime_scope_set_valid);
            reveal(vstd::laws_eq::obeys_deep_eq);
            broadcast use {
                vstd::std_specs::hash::group_hash_axioms,
                vstd::std_specs::borrow::group_borrow_axioms,
                vstd::set::group_set_lemmas,
                Set::lemma_map_contains,
            };
            if result {
                let key = choose|key: String| #[trigger] self.live@.contains(key) && key@ == id@;
                assert(self.live.deep_view().contains(key@));
            }
            if self.live.deep_view().contains(id@) {
                let key = choose|key: String| self.live@.contains(key) && #[trigger] key@ == id@;
                assert(key@ == id@);
            }
        }
        result
    }
}
