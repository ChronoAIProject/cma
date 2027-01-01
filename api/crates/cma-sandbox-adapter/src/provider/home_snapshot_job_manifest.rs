use k8s_openapi::api::core::v1::{Container, Pod};
use serde_json::json;

use super::home_export_job_name::home_export_job_prefix;

pub const LABEL: &str = "cma/home-export-managed-by";
pub const REQUEST: &str = "cma/home-export-request";
pub const DIGEST: &str = "cma/home-export-digest";
pub const INPUT: &str = "cma/home-export-input";
pub const OUTPUT: &str = "/var/lib/cma-export";

pub struct HomeExportJobInputs<'a> {
    pub namespace: &'a str,
    pub controller: &'a str,
    pub image: &'a str,
    pub digest: &'a str,
    pub volume_reference: &'a str,
    pub request_json: &'a str,
    pub export_json: &'a str,
}

#[derive(Debug)]
pub struct InvalidExportPodSpec;

// formal: core — Format the original Pod name from the checked 48-byte digest prefix. | provider::home_export_job_name::home_export_job_prefix
pub fn export_pod_name(digest: &str) -> Option<String> {
    let prefix = home_export_job_prefix(digest.as_bytes())?;
    let prefix = std::str::from_utf8(prefix).ok()?;
    Some(format!("cma-export-{prefix}"))
}

// formal: core — Build the original Kubernetes Pod using the proved name and the exact caller-supplied canonical annotations. | provider::home_export_job_name::home_export_job_prefix
pub fn desired_export_pod(inputs: HomeExportJobInputs<'_>) -> Result<Pod, InvalidExportPodSpec> {
    let security = json!({"allowPrivilegeEscalation":false,"readOnlyRootFilesystem":true,"capabilities":{"drop":["ALL"]}});
    let export: Container = serde_json::from_value(json!({
        "name":"export", "image":inputs.image, "imagePullPolicy":"IfNotPresent",
        "command":["/usr/local/bin/layer4-runtime"],
        "args":["--export-home-snapshot","/var/run/cma-export/request.json",OUTPUT],
        "terminationMessagePath":"/dev/termination-log", "terminationMessagePolicy":"File",
        "securityContext":security,
        "resources":{"requests":{"cpu":"250m","memory":"256Mi","ephemeral-storage":"1Gi"},"limits":{"cpu":"2","memory":"2Gi","ephemeral-storage":"20Gi"}},
        "volumeMounts":[
            {"name":"snapshot","mountPath":"/home/cma","subPath":"home","readOnly":true},
            {"name":"snapshot","mountPath":"/var/lib/cma-runtime","subPath":"state","readOnly":true},
            {"name":"snapshot","mountPath":"/var/lib/cma-transfer","subPath":"transfer","readOnly":true},
            {"name":"input","mountPath":"/var/run/cma-export","readOnly":true},
            {"name":"output","mountPath":OUTPUT}
        ]
    })).map_err(|_| InvalidExportPodSpec)?;
    let transfer: Container = serde_json::from_value(json!({
        "name":"transfer", "image":inputs.image, "imagePullPolicy":"IfNotPresent",
        "command":["/bin/sleep"], "args":["infinity"],
        "terminationMessagePath":"/dev/termination-log", "terminationMessagePolicy":"File",
        "env":[{"name":"CMA_EXPORT_POD_UID","valueFrom":{"fieldRef":{"apiVersion":"v1","fieldPath":"metadata.uid"}}}],
        "securityContext":security,
        "resources":{"requests":{"cpu":"10m","memory":"32Mi"},"limits":{"cpu":"250m","memory":"128Mi"}},
        "volumeMounts":[{"name":"output","mountPath":OUTPUT,"readOnly":true}]
    })).map_err(|_| InvalidExportPodSpec)?;
    serde_json::from_value(json!({
        "apiVersion":"v1", "kind":"Pod",
        "metadata":{
            "name":export_pod_name(inputs.digest).ok_or(InvalidExportPodSpec)?, "namespace":inputs.namespace,
            "labels":{LABEL:inputs.controller,"app.kubernetes.io/name":"cma-snapshot-export"},
            "annotations":{
                REQUEST:inputs.request_json,
                DIGEST:inputs.digest,
                INPUT:inputs.export_json
            }
        },
        "spec":{
            "restartPolicy":"Never", "activeDeadlineSeconds":7200, "terminationGracePeriodSeconds":1,
            "runtimeClassName":"gvisor", "nodeSelector":{"sandbox.gke.io/runtime":"gvisor"},
            "tolerations":[{"key":"sandbox.gke.io/runtime","operator":"Equal","value":"gvisor","effect":"NoSchedule"}],
            "serviceAccountName":"default", "automountServiceAccountToken":false, "enableServiceLinks":false,
            "securityContext":{"runAsNonRoot":true,"runAsUser":10001,"runAsGroup":10001,"fsGroup":10001,"fsGroupChangePolicy":"OnRootMismatch","seccompProfile":{"type":"RuntimeDefault"}},
            "initContainers":[export], "containers":[transfer],
            "volumes":[
                {"name":"snapshot","persistentVolumeClaim":{"claimName":inputs.volume_reference,"readOnly":true}},
                {"name":"input","downwardAPI":{"defaultMode":292,"items":[{"path":"request.json","fieldRef":{"apiVersion":"v1","fieldPath":format!("metadata.annotations['{INPUT}']")}}]}},
                {"name":"output","emptyDir":{"sizeLimit":"17Gi"}}
            ]
        }
    })).map_err(|_| InvalidExportPodSpec)
}
