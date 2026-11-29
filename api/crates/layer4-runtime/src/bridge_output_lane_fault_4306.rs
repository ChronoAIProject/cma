use layer3_adapter::{lane_fault_4306::Arm, owner_protocol::TransportOwner};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use super::{Journal, RetainedFrame, RetainedOutputEvidence};

pub(crate) struct Trace(TransportOwner);

impl Trace {
    pub(crate) async fn for_owner(owner: Option<TransportOwner>) -> Option<Self> {
        let owner = owner?;
        let arm = Arm::read().await?;
        (arm.agent_id == owner.agent_id).then_some(Self(owner))
    }

    pub(super) fn accepted(&self, stream_id: Uuid, cursor: u64, duplicate: bool) {
        tracing::info!(
            agent_id = %self.0.agent_id, instance_id = %self.0.instance_id, epoch = self.0.epoch,
            %stream_id, cursor, duplicate, "runtime output ACK accepted"
        );
    }

    pub(super) fn released(&self, stream_id: Uuid, frame: &RetainedFrame) {
        tracing::info!(
            agent_id = %self.0.agent_id, instance_id = %self.0.instance_id, epoch = self.0.epoch,
            %stream_id, cursor = frame.cursor, payload_sha256 = %payload_hash(frame),
            "retained runtime output cursor released"
        );
    }

    pub(super) fn boundary(&self, stream_id: Uuid, journal: &Journal) {
        let first_retained = journal.held.front().map_or_else(
            || journal.last_cursor.saturating_add(1),
            |frame| frame.cursor,
        );
        tracing::info!(
            agent_id = %self.0.agent_id, instance_id = %self.0.instance_id, epoch = self.0.epoch,
            %stream_id, acknowledged_through = journal.acknowledged_through(), first_retained,
            observed_through = journal.last_cursor, "runtime output boundary after ACK"
        );
    }

    pub(crate) fn retained(&self, evidence: Option<RetainedOutputEvidence>, frame: &RetainedFrame) {
        let Some(evidence) = evidence else {
            return;
        };
        let boundary = &evidence.boundary;
        if frame.cursor < boundary.first_retained || frame.cursor > boundary.observed_through {
            return;
        }
        tracing::info!(
            agent_id = %self.0.agent_id, instance_id = %self.0.instance_id, epoch = self.0.epoch,
            stream_id = %boundary.stream_id, cursor = frame.cursor,
            payload_sha256 = %payload_hash(frame),
            acknowledged_through = boundary.acknowledged_through,
            first_retained = boundary.first_retained, observed_through = boundary.observed_through,
            "runtime output cursor retained before delivery"
        );
    }

    pub(crate) fn pending(&self, evidence: Option<RetainedOutputEvidence>) {
        let Some(evidence) = evidence else {
            return;
        };
        let boundary = &evidence.boundary;
        if boundary.first_retained <= boundary.observed_through {
            tracing::info!(
                agent_id = %self.0.agent_id, instance_id = %self.0.instance_id, epoch = self.0.epoch,
                stream_id = %boundary.stream_id, acknowledged_through = boundary.acknowledged_through,
                first_retained = boundary.first_retained, observed_through = boundary.observed_through,
                "runtime output awaiting ACK"
            );
        }
    }
}

fn payload_hash(frame: &RetainedFrame) -> String {
    format!("{:x}", Sha256::digest(&frame.bytes))
}
