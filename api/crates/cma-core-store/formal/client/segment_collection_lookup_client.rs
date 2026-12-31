use cma_core_store::agent_log_segments::collection_lookup::route::{select, CollectionRoute};
use vstd::prelude::*;

verus! {

fn named_handles_and_fallback_match_original_collections() {
    proof {
        reveal_strlit("agent_log_heads");
        reveal_strlit("agent_log_segments");
        reveal_strlit("agent_log_publications");
        reveal_strlit("agent_log_projections");
        reveal_strlit("agent_log_evidence");
        reveal_strlit("agent_log_audits");
        reveal_strlit("agent_log_active_proofs_v1");
    }
    let heads = select("agent_log_heads");
    let seals = select("agent_log_segments");
    let publications = select("agent_log_publications");
    let projections = select("agent_log_projections");
    let evidence = select("agent_log_evidence");
    let audits = select("agent_log_audits");
    let fallback = select("agent_log_active_proofs_v1");
    assert(heads == CollectionRoute::Heads && seals == CollectionRoute::Seals && publications == CollectionRoute::Publications && projections == CollectionRoute::Projections && evidence == CollectionRoute::Evidence && audits == CollectionRoute::Audits && fallback == CollectionRoute::AgentDatabase); // checks segment_collection_route_rule with named_handles_and_fallback_match_original_collections in segment_collection_lookup::existing_handles_and_lazy_fallback_keep_exact_names_and_concerns
}

}
