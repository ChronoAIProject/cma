use cma_operation_runner::fenced_timeout::agent_local_fence_rules::{
    agent_local_fence, LocalFenceUpdate,
};

#[test]
fn binds_the_watermark_and_selects_each_entry_independently() {
    assert_eq!(
        agent_local_fence(Some((4, 9)), Some(3), 50, Some((3, 2)), None),
        None
    );
    assert_eq!(agent_local_fence(Some((4, 9)), None, 8, None, None), None);
    assert_eq!(
        agent_local_fence(Some((4, 9)), Some(4), 9, Some((4, 9)), Some((5, 8))),
        Some(LocalFenceUpdate {
            generation: 4,
            fence: 9,
            remove_active: true,
            remove_staged: false,
        })
    );
    assert_eq!(
        agent_local_fence(Some((4, 9)), None, 9, Some((3, 9)), Some((5, 10))),
        Some(LocalFenceUpdate {
            generation: 4,
            fence: 9,
            remove_active: true,
            remove_staged: false,
        })
    );
    assert_eq!(
        agent_local_fence(None, None, 0, None, Some((5, 0))),
        Some(LocalFenceUpdate {
            generation: 0,
            fence: 0,
            remove_active: false,
            remove_staged: true,
        })
    );
    assert_eq!(
        agent_local_fence(Some((4, 9)), Some(5), 1, None, Some((5, 1))),
        Some(LocalFenceUpdate {
            generation: 5,
            fence: 1,
            remove_active: false,
            remove_staged: true,
        })
    );
}
