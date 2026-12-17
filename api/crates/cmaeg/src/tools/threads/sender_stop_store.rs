use super::sender_stop::StopError;
use crate::records::{mongo::sender_stop::*, RecordClient};
use cma_resource_execution_protocol::sender::SenderStopRequestV1;
use cmaeg_core::seal::MasterKeyRing;
use std::sync::Arc;
use tokio::sync::Mutex;

pub(super) struct Store {
    client: RecordClient,
    keys: Arc<MasterKeyRing>,
    installed: Mutex<Option<Arc<SenderStopRecords>>>,
    #[cfg(test)]
    recording: Option<Arc<Recording>>,
}

impl Store {
    pub fn new(client: RecordClient, keys: Arc<MasterKeyRing>) -> Self {
        Self {
            client,
            keys,
            installed: Mutex::new(None),
            #[cfg(test)]
            recording: None,
        }
    }

    pub async fn refresh(&self) -> Result<bool, StopError> {
        let mut installed = self.installed.lock().await;
        if installed.is_none() {
            *installed = SenderStopRecords::open_if_installed(&self.client)
                .await?
                .map(Arc::new);
        }
        Ok(installed.is_some())
    }

    pub async fn write(
        &self,
        request: &SenderStopRequestV1,
        intent: SenderStopWrite<'_>,
    ) -> Result<(), StopError> {
        let admitted = AdmittedSenderStop::verify(request, request, &request.sender)?;
        let records = self.installed.lock().await.clone();
        if let Some(records) = records {
            records.write(&self.keys, &admitted, intent).await?;
        }
        #[cfg(test)]
        if let Some(recording) = &self.recording {
            recording.write(request, intent)?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn recording(&mut self) -> Arc<Recording> {
        let recording = Arc::new(Recording::default());
        self.recording = Some(recording.clone());
        recording
    }
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct Recording {
    pub requested: tokio::sync::Notify,
    pub stages: std::sync::Mutex<Vec<SenderStopStage>>,
    pub receipt:
        std::sync::Mutex<Option<cma_resource_execution_protocol::sender::SenderStopReceiptV1>>,
    pub fail: std::sync::Mutex<Option<SenderStopStage>>,
}

#[cfg(test)]
impl Recording {
    fn write(
        &self,
        request: &SenderStopRequestV1,
        intent: SenderStopWrite<'_>,
    ) -> Result<(), StopError> {
        let stage = match intent {
            SenderStopWrite::Request => SenderStopStage::Requested,
            SenderStopWrite::Barrier(_) => SenderStopStage::BarrierRecorded,
            SenderStopWrite::Receipt { receipt, .. } => {
                receipt
                    .validate_for(
                        request,
                        &request.sender,
                        receipt.barrier_sequence,
                        &receipt.effects,
                    )
                    .map_err(SenderStopWriteError::from)?;
                SenderStopStage::ReceiptRecorded
            }
        };
        if self.fail.lock().unwrap().as_ref() == Some(&stage) {
            return Err(StopError::Uncertain);
        }
        let mut stages = self.stages.lock().unwrap();
        if !stages.contains(&stage) {
            stages.push(stage);
        }
        if stage == SenderStopStage::Requested {
            self.requested.notify_one();
        }
        if let SenderStopWrite::Receipt { receipt, .. } = intent {
            *self.receipt.lock().unwrap() = Some(receipt.clone());
        }
        Ok(())
    }
}
