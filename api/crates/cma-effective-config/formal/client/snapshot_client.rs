use cma_effective_config::checked_snapshot as snapshot;

verus! {

pub fn check_dependency(same_name: bool, registered: bool) {
    let allowed = snapshot::dependency_allowed(same_name, registered);
    let ghost expected = match (same_name, registered) {
        (false, true) => true,
        _ => false,
    };
    assert(allowed == expected); // checks dependency_rule as snapshot_dependency with check_dependency in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

proof fn dependency_examples() {
    assert(snapshot::dependency_rule(false, true, true));
    assert(snapshot::dependency_rule(false, false, false));
    assert(snapshot::dependency_rule(true, true, false));
    assert(snapshot::dependency_rule(true, false, false));
}

pub fn check_distinct(unique: usize, descriptors: usize) {
    let allowed = snapshot::registry_names_distinct(unique, descriptors);
    assert(allowed == (unique == descriptors)); // checks distinct_rule as snapshot_distinct with check_distinct in observation::registry_self_edges_fail_and_dependency_order_stays_literal
}

proof fn count_examples() {
    assert(snapshot::distinct_rule(0, 0, true));
    assert(snapshot::distinct_rule(2, 2, true));
    assert(snapshot::distinct_rule(1, 2, false));
    assert(snapshot::distinct_rule(2, 1, false));
}

pub fn check_registry_size(total: usize, row: usize) {
    let next = snapshot::add_registry_row(total, row);
    let ghost combined = total as int + row as int;
    assert(next == if combined > usize::MAX { None } else { Some(combined as usize) }); // checks registry_size_rule as snapshot_registry_size with check_registry_size in observation::registry_budget_preserves_the_exact_limit
}

proof fn registry_size_examples() {
    assert(snapshot::registry_size_rule(1024, 256, Some(1280)));
    assert(snapshot::registry_size_rule((usize::MAX - 1) as usize, 1, Some(usize::MAX)));
    assert(snapshot::registry_size_rule(usize::MAX, 1, None));
}

pub fn check_event_size(payload: usize, framing: usize) {
    let allowed = snapshot::event_fits(payload, framing);
    assert(!allowed == (payload as int + framing as int >= 196609)); // checks event_size_rule as snapshot_event_size with check_event_size in observation::encoded_coverage_is_bounded_after_the_registry_budget
}

proof fn event_size_examples() {
    assert(snapshot::event_size_rule(196608, 0, true));
    assert(snapshot::event_size_rule(196609, 0, false));
    assert(snapshot::event_size_rule(196606, 2, true));
    assert(snapshot::event_size_rule(196607, 2, false));
    assert(snapshot::event_size_rule(0, 196609, false));
    assert(snapshot::event_size_rule(usize::MAX, 1, false));
}

pub fn check_framed_length(payload: usize, framing: usize) {
    let length = snapshot::framed_event_length(payload, framing);
    let ghost bytes = payload as int + framing as int;
    assert(length == if bytes < 196609 { Some(bytes as usize) } else { None }); // checks framed_length_rule as snapshot_framed_length with check_framed_length in observation::encoded_coverage_is_bounded_after_the_registry_budget
}

proof fn framed_length_examples() {
    assert(snapshot::framed_length_rule(0, 0, Some(0)));
    assert(snapshot::framed_length_rule(196520, 87, Some(196607)));
    assert(snapshot::framed_length_rule(196521, 87, Some(196608)));
    assert(snapshot::framed_length_rule(196522, 87, None));
    assert(snapshot::framed_length_rule(0, 196609, None));
    assert(snapshot::framed_length_rule(usize::MAX, 1, None));
}

pub fn check_publication_projection(publication: Option<u16>, witness: u16) {
    let project = |payload: u16| -> (projected: (u16, u16))
        ensures projected == (witness, payload),
    {
        (witness, payload)
    };
    let result = snapshot::map_published_snapshot(publication, project);
    let ghost expected = match publication {
        Some(payload) => Some((witness, payload)),
        None => None,
    };
    assert(result == expected); // checks publication_projection_rule as snapshot_publication_projection with check_publication_projection in observation::snapshot_installation_returns_the_original_bytes_and_first_identity
}

pub fn publication_projection_examples() {
    let project = |payload: u16| -> (projected: u16)
        requires payload == 71,
        ensures projected == 17,
    {
        17
    };
    proof {
        assert(snapshot::publication_projection_available(None::<u16>, project));
        assert(snapshot::publication_projection_rule(None::<u16>, project, None));
        assert(!snapshot::publication_projection_rule(None::<u16>, project, Some(17)));
        assert(snapshot::publication_projection_available(Some(71), project));
        assert(snapshot::publication_projection_rule(Some(71), project, Some(17)));
    }
}

pub fn check_value_size(protected: bool, kind: snapshot::ValueSize) {
    let bytes = snapshot::row_value_bound(protected, kind);
    let ghost expected = match (protected, kind) {
        (false, snapshot::ValueSize::Origin) => 255usize,
        (false, snapshot::ValueSize::OriginList) => 2066usize,
        (false, snapshot::ValueSize::Other) => 40usize,
        (true, _) => 10usize,
    };
    assert(bytes == expected); // checks value_size_rule as snapshot_value_size with check_value_size in observation::registry_budget_keeps_the_value_kind_allowances
}

proof fn value_size_examples() {
    assert(snapshot::value_size_rule(false, snapshot::ValueSize::Origin, 255));
    assert(snapshot::value_size_rule(false, snapshot::ValueSize::OriginList, 2066));
    assert(snapshot::value_size_rule(true, snapshot::ValueSize::OriginList, 10));
    assert(snapshot::value_size_rule(false, snapshot::ValueSize::Other, 40));
}

pub fn check_frame_event() {
    let prefix: &[u8] = &[b'{'];
    let payload: &[u8] = &[b'7', b'1'];
    let suffix: &[u8] = &[b'}', b'\n'];
    let frame = snapshot::frame_event(prefix, payload, suffix, 5);
    assert(frame@ =~= seq![123u8, 55, 49, 125, 10]); // checks framing_rule as snapshot_framing with check_frame_event in observation::empty_registry_publishes_literal_canonical_digests_and_payload
}

pub fn check_startup_event() {
    let payload: &[u8] = b"null";
    let event = snapshot::frame_startup_event(payload);
    let ghost expected = br#"{"event":"effective_config","level":"INFO","target":"cma_effective_config","payload":"#@
        + payload@ + b"}\n"@;
    let ghost exact = match &event {
        Some(bytes) => bytes@ =~= expected,
        None => false,
    };
    assert(exact); // checks startup_event_rule as startup_event with check_startup_event in observation::empty_registry_publishes_literal_canonical_digests_and_payload
}

pub fn check_complete_row_bound() {
    let row = snapshot::complete_row_bound(7, 8, 10, 13);
    let over = snapshot::complete_row_bound(usize::MAX, 8, 10, 13);
    assert(row == Some(255) && over is None); // checks row_bound_rule as complete_row_bound with check_complete_row_bound in observation::registry_budget_keeps_the_value_kind_allowances
}

pub fn check_complete_registry_bound() {
    let limit: &[usize] = &[1, 195583];
    let above: &[usize] = &[1, 195584];
    let last = snapshot::complete_registry_bound(limit);
    let first_refused = snapshot::complete_registry_bound(above);
    proof {
        assert(limit@ =~= seq![1usize, 195583]);
        assert(above@ =~= seq![1usize, 195584]);
        assert(snapshot::row_size_sum(limit@, 2) == 195584) by (compute);
        assert(snapshot::row_size_sum(above@, 2) == 195585) by (compute);
    }
    assert(last == Some(196608) && first_refused is None); // checks registry_bound_rule as complete_registry_bound with check_complete_registry_bound in observation::registry_budget_preserves_the_exact_limit
}

}
