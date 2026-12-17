use cmaeg_core::ids::RecordId;

pub(super) fn record(index: usize) -> RecordId {
    RecordId::new(format!("00000000-0000-4000-8000-{index:012}")).unwrap()
}
