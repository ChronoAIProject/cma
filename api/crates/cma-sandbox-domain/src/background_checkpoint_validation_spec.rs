use cma_types::resource_access::has_non_whitespace;

verus! {

pub open spec fn background_capture_owner_rule(
    home: &str, sandbox: &str, epoch: u64, high_water: u64, capture: &str, expected: &str,
) -> bool {
    home@ == sandbox@ && epoch <= high_water && capture@ == expected@
}

pub open spec fn background_capture_work_rule(
    started: Option<u64>, ready: Option<u64>, next_fence: u64, lease: Option<(&str, u64, Option<u64>)>,
) -> bool {
    &&& started is Some
    &&& next_fence > 0
    &&& ready is Some
    &&& lease is Some ==> {
        let (holder, fence, expires) = lease->0;
        has_non_whitespace(holder@) && 0 < fence < next_fence && expires is Some
    }
}

pub open spec fn background_capture_generation_rule(generation: Option<u64>, selected: Option<u64>) -> bool {
    &&& (selected is Some) == (generation matches Some(value) && value > 0)
    &&& selected is Some ==> selected == generation
}

pub open spec fn background_capture_flags_rule(published: bool, cancelled: bool) -> bool {
    !(published && cancelled)
}

pub open spec fn background_capture_view_rule(
    observed: (&str, &str, &str), expected: (&str, &str, &str), ready: bool, volume: Option<&str>,
) -> bool {
    observed.0@ == expected.0@ && observed.1@ == expected.1@ && observed.2@ == expected.2@
        && (ready ==> volume is Some)
}

pub open spec fn background_capture_upload_rule(job_ready: Option<bool>) -> bool {
    job_ready matches Some(ready) && ready
}

pub open spec fn background_capture_publication_rule(published: bool, uploaded: bool) -> bool {
    published ==> uploaded
}

pub open spec fn background_export_inputs_rule<T>(
    snapshot: Option<T>, generation: Option<u64>, read: Option<(T, u64)>,
) -> bool {
    &&& (read is Some) == (snapshot is Some && generation is Some)
    &&& read is Some ==> read->0 == (snapshot->0, generation->0)
}

}
