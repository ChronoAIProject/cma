verus! {

use cma_sandbox_domain::placement::placement_observation_result;

pub closed spec fn admitted_connection_page_size(limit: &ConnectionPageLimit) -> u16 {
    limit.0
}

pub open spec fn connection_page_read_result(
    limit: u16,
    maximum: u16,
    buckets: Option<&[u16]>,
    result: ConnectionPageRead<'_>,
) -> bool {
    let bounded = 0 < limit <= maximum;
    let empty = buckets matches Some(assigned) && assigned@.len() == 0;
    &&& (result is Invalid <==> !bounded)
    &&& (result is Empty <==> bounded && empty)
    &&& (result is Read <==> bounded && !empty)
    &&& (result matches ConnectionPageRead::Read { buckets: queried, limit: admitted }
        ==> queried == buckets && admitted_connection_page_size(&admitted) == limit)
}

pub open spec fn connection_page_query_limit_result(limit: &ConnectionPageLimit, result: i64) -> bool {
    result as int == (admitted_connection_page_size(limit) as int) + 1
}

pub open spec fn connection_page_has_more_result(rows: usize, limit: &ConnectionPageLimit, result: bool) -> bool {
    result <==> rows as int > admitted_connection_page_size(limit) as int
}

pub open spec fn discovery_row_result<T>(
    before: Seq<T>,
    after: Seq<T>,
    scope: &WorkScope<'_>,
    revision: u64,
    shard: u16,
    canonical_shard: u16,
    candidate: T,
    result: Result<(), OutsidePlacement>,
) -> bool {
    let accepted = result is Ok;
    &&& placement_observation_result(
        scope.placement_revision, revision, shard, canonical_shard, scope.buckets@, accepted,
    )
    &&& after == if accepted { before.push(candidate) } else { before }
}

pub open spec fn cursor_result<Row>(
    rows: &[Row], limit: u16, placement_revision: u64, result: Option<ScopedCursor<&Row>>,
) -> bool {
    &&& (result is Some <==> 0 < rows@.len() && rows@.len() == limit as nat)
    &&& (result is Some ==> result->Some_0.placement_revision == placement_revision
        && *result->Some_0.after == rows@[rows@.len() - 1])
}

}
