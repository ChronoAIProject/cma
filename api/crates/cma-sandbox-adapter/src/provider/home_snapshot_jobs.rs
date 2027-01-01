use k8s_openapi::api::core::v1::Pod;
use kube::{api::PostParams, Api};

use super::home_export_observation_policy::{export_creation_route, ExportCreateRoute};

// formal: blocked — Forward the single Kubernetes read. | kube::Api::get_opt | Preserve the observed optional Pod or the original provider error. | home_export_observation::exporter_provider_read_preserves_pod_absence_and_api_failure
pub async fn read_export_pod(pods: &Api<Pod>, name: &str) -> Result<Option<Pod>, kube::Error> {
    pods.get_opt(name).await
}

#[derive(Debug)]
pub enum ExportScheduleError {
    Read(kube::Error),
    Create(kube::Error),
}

// formal: core — Submit one POST only after absence; recover a failed POST with the original read. | provider::home_export_observation_policy::export_creation_route
pub async fn schedule_export_pod(
    pods: &Api<Pod>,
    desired: &Pod,
    name: &str,
) -> Result<Pod, ExportScheduleError> {
    let original = read_export_pod(pods, name).await.map_err(ExportScheduleError::Read)?;
    match export_creation_route(original) {
        ExportCreateRoute::Existing(pod) => Ok(pod),
        ExportCreateRoute::Missing => match pods.create(&PostParams::default(), desired).await {
            Ok(pod) => Ok(pod),
            Err(error) => {
                let observed = read_export_pod(pods, name).await.map_err(ExportScheduleError::Read)?;
                match export_creation_route(observed) {
                    ExportCreateRoute::Existing(pod) => Ok(pod),
                    ExportCreateRoute::Missing => Err(ExportScheduleError::Create(error)),
                }
            }
        },
    }
}
