verus! {

pub open spec fn watch_layout_sum(layout: WatchLayout) -> int {
    layout.value_size as int + layout.value_align as int - 1
        + 9 * (layout.notify_size as int + layout.notify_align as int - 1)
        + 6 * (layout.word_size as int + layout.word_align as int - 1)
        + layout.value_align as int + layout.notify_align as int
        + layout.lock_backing as int
        + layout.reservation_size as int + 2 * layout.word_size as int
        + layout.reservation_align as int
}

pub open spec fn ingress_watch_layout_rule(
    supported: bool,
    layout: WatchLayout,
    result: Result<usize, AdmissionRefusal>,
) -> bool {
    if !supported {
        result matches Err(AdmissionRefusal::InvalidPlan { phase })
            && phase == "unsupported watch platform layout"
    } else if layout.value_align == 0 || layout.notify_align == 0 || layout.word_align == 0
        || watch_layout_sum(layout) > u32::MAX as int {
        result matches Err(AdmissionRefusal::InvalidPlan { phase })
            && phase == "watch backing storage"
    } else {
        result matches Ok(bytes) && bytes as int == watch_layout_sum(layout)
    }
}

}
