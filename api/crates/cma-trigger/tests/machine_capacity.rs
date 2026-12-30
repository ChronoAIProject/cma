use std::sync::Mutex;

use async_trait::async_trait;
use cma_trigger::{
    machine_capacity::{resolve_inline_machine_capacity, InlineMachineCapacitySource},
    machine_capacity_rules::MachinePoolObservation,
};

type Capacity = (u32, u32);
const BOOTSTRAP: Capacity = (1_000, 1_024);

#[derive(Debug, PartialEq, Eq)]
enum Read {
    SelectedPool,
    Release,
}

struct MachineSource {
    selected: Mutex<Option<MachinePoolObservation<Capacity>>>,
    released_immutable: Option<bool>,
    reads: Mutex<Vec<Read>>,
}

impl MachineSource {
    fn new(selected: MachinePoolObservation<Capacity>, released_immutable: Option<bool>) -> Self {
        Self {
            selected: Mutex::new(Some(selected)),
            released_immutable,
            reads: Mutex::default(),
        }
    }

    fn take_reads(&self) -> Vec<Read> {
        std::mem::take(&mut *self.reads.lock().unwrap())
    }
}

#[async_trait]
impl InlineMachineCapacitySource for MachineSource {
    type Capacity = Capacity;

    async fn selected_pool(&self) -> MachinePoolObservation<Capacity> {
        self.reads.lock().unwrap().push(Read::SelectedPool);
        self.selected
            .lock()
            .unwrap()
            .take()
            .expect("one pool lookup")
    }

    fn released_machine_image_is_immutable(&self) -> Option<bool> {
        self.reads.lock().unwrap().push(Read::Release);
        self.released_immutable
    }
}

#[tokio::test]
async fn machine_pool_is_authoritative_even_when_its_lookup_or_image_fails() {
    for (observation, expected) in [
        (
            MachinePoolObservation::Selected {
                immutable: true,
                capacity: (3_000, 6_144),
            },
            Some((3_000, 6_144)),
        ),
        (
            MachinePoolObservation::Selected {
                immutable: false,
                capacity: (3_000, 6_144),
            },
            None,
        ),
        (MachinePoolObservation::LookupFailed, None),
    ] {
        let source = MachineSource::new(observation, Some(true));
        assert_eq!(
            resolve_inline_machine_capacity(&source, BOOTSTRAP).await,
            expected
        );
        assert_eq!(source.take_reads(), [Read::SelectedPool]);
    }
}

#[tokio::test]
async fn absent_machine_pool_reads_the_release_once_and_requires_an_immutable_pin() {
    for (released_immutable, expected) in [
        (Some(true), Some((1_000, 1_024))),
        (Some(false), None),
        (None, None),
    ] {
        let source = MachineSource::new(MachinePoolObservation::Absent, released_immutable);
        assert_eq!(
            resolve_inline_machine_capacity(&source, BOOTSTRAP).await,
            expected
        );
        assert_eq!(source.take_reads(), [Read::SelectedPool, Read::Release]);
    }
}
