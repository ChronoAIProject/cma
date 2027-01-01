//! Drain historical operator definitions once the serving pool is unambiguous.

use std::future::Future;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("legacy_drain_spec.rs");

/// Read the selected target once before asking whether the legacy pool may drain.
// formal: core — Observe only the checked lane selection before applying the checked drain rule. | legacy_drain::legacy_selected_pool
pub fn reconcile_legacy<'a, 'image, E, Read, Observe>(
    lanes: &[(bool, Option<&'a str>)],
    machine: bool,
    replicas: u32,
    image: &'image str,
    observe: Observe,
) -> impl Future<Output = Result<bool, E>> + use<'a, 'image, E, Read, Observe>
where
    Observe: FnOnce(&'a str) -> Read,
    Read: Future<Output = Result<Option<(u32, String)>, E>>,
{
    let selected_pool = legacy_selected_pool(lanes, machine);
    async move {
        let selected = match selected_pool {
            Some(id) => observe(id).await?,
            None => None,
        };
        Ok(legacy_pool_can_drain(
            replicas,
            image,
            selected
                .as_ref()
                .map(|(replicas, image)| (*replicas, image.as_str())),
        ))
    }
}

/// Use the earliest record of the requested lane, even when it has no selected pool.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_selected_pool_rule(lanes@, machine, result)))]
pub fn legacy_selected_pool<'a>(
    lanes: &[(bool, Option<&'a str>)],
    machine: bool,
) -> Option<&'a str> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= lanes.len(),
            forall |prior: int| 0 <= prior < index ==> (#[trigger] lanes@[prior]).0 != machine,
        decreases lanes.len() - index,
    ))]
    while index < lanes.len() {
        if lanes[index].0 == machine {
            return lanes[index].1;
        }
        index += 1;
    }
    None
}

/// Preserve positive demand unless the selected target serves or has a different image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_drain_rule(replicas, image, selected, result)))]
pub fn legacy_pool_can_drain(replicas: u32, image: &str, selected: Option<(u32, &str)>) -> bool {
    replicas == 0
        || match selected {
            Some((selected_replicas, selected_image)) => {
                selected_replicas > 0 || selected_image != image
            }
            None => false,
        }
}
