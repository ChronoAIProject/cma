verus! {

/// The cached handle is identified by its exact persisted collection name.
pub open spec fn segment_collection_route_rule(name: Seq<char>, route: CollectionRoute) -> bool {
    match route {
        CollectionRoute::Heads => name == HEADS@,
        CollectionRoute::Seals => name == SEGMENTS@,
        CollectionRoute::Publications => name == PUBLICATIONS@,
        CollectionRoute::Projections => name == PROJECTIONS@,
        CollectionRoute::Evidence => name == EVIDENCE@,
        CollectionRoute::Audits => name == AUDITS@,
        CollectionRoute::AgentDatabase => name != HEADS@ && name != SEGMENTS@
            && name != PUBLICATIONS@ && name != PROJECTIONS@ && name != EVIDENCE@
            && name != AUDITS@,
    }
}

}
