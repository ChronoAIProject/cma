//! Drain historical operator definitions once the serving pool is unambiguous.

use std::future::Future;

use crate::warm_pool::{LaneRelease, WarmPoolLane};

pub async fn reconcile_legacy<'a, E, Read>(
    lanes: &'a [LaneRelease],
    lane: WarmPoolLane,
    replicas: u32,
    image: &str,
    observe: impl FnOnce(&'a str) -> Read,
) -> Result<bool, E>
where
    Read: Future<Output = Result<Option<(u32, String)>, E>>,
{
    let selected = match legacy_selected_lane(lanes, lane)
        .and_then(|index| lanes[index].active_default_pool_id.as_deref())
    {
        Some(id) => observe(id).await?,
        None => None,
    };
    Ok(legacy_pool_can_drain(
        replicas,
        image,
        selected.as_ref().map(|(replicas, image)| (*replicas, image.as_str())),
    ))
}

pub fn legacy_selected_lane(lanes: &[LaneRelease], lane: WarmPoolLane) -> Option<usize> {
    lanes.iter().position(|release| release.lane == lane)
}

pub fn legacy_pool_can_drain(replicas: u32, image: &str, selected: Option<(u32, &str)>) -> bool {
    replicas == 0
        || match selected {
            Some((selected_replicas, selected_image)) => {
                selected_replicas > 0 || selected_image != image
            }
            None => false,
        }
}
