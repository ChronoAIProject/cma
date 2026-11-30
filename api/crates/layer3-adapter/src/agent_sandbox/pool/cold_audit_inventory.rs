use std::collections::{BTreeMap, BTreeSet};

use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::DynamicObject, ResourceExt};
use serde_json::Value;

use super::{
    retirement_inventory::{associated, dependent_capacity, recorded_claim_pool},
    ColdPoolOperation, NativePoolBinding, API_VERSION, POOL_RESOURCE, TEMPLATE_RESOURCE,
};

pub(super) const COLLECTIONS: [(&str, &str, &str); Inventory::COUNT] = [
    (API_VERSION, POOL_RESOURCE, "SandboxWarmPool"),
    (API_VERSION, TEMPLATE_RESOURCE, "SandboxTemplate"),
    (API_VERSION, "sandboxclaims", "SandboxClaim"),
    ("agents.x-k8s.io/v1beta1", "sandboxes", "Sandbox"),
    ("v1", "pods", "Pod"),
    ("v1", "persistentvolumeclaims", "PersistentVolumeClaim"),
];

pub(super) struct Inventory<'a> {
    namespace: &'a str,
    version: &'a str,
    lists: BTreeMap<&'static str, Vec<Value>>,
}

impl<'a> Inventory<'a> {
    pub(super) const COUNT: usize = 6;

    pub(super) fn new(namespace: &'a str, version: &'a str) -> Self {
        Self {
            namespace,
            version,
            lists: BTreeMap::new(),
        }
    }

    pub(super) fn add(&mut self, uri: &str, list: &Value, exact: bool) -> Option<()> {
        let (path, query) = uri.split_once('?').unwrap_or((uri, ""));
        let (version, resource, kind) =
            COLLECTIONS.into_iter().find(|(version, resource, _)| {
                let root = if *version == "v1" { "api" } else { "apis" };
                path == format!("/{root}/{version}/namespaces/{}/{resource}", self.namespace)
            })?;
        let params: Vec<_> = url::form_urlencoded::parse(query.as_bytes()).collect();
        if exact {
            if params.len() != 2
                || !params
                    .iter()
                    .any(|(key, value)| key == "resourceVersion" && value == self.version)
                || !params
                    .iter()
                    .any(|(key, value)| key == "resourceVersionMatch" && value == "Exact")
            {
                return None;
            }
        } else if !query.is_empty() {
            return None;
        }

        if list["apiVersion"] != version
            || list["kind"] != format!("{kind}List")
            || list["metadata"]["resourceVersion"] != self.version
            || !(list["metadata"]["continue"].is_null() || list["metadata"]["continue"] == "")
            || self.lists.contains_key(resource)
        {
            return None;
        }
        let items = list["items"].as_array()?;
        let mut names = BTreeSet::new();
        let mut uids = BTreeSet::new();
        for item in items {
            let metadata = item.get("metadata")?;
            let name = metadata.get("name")?.as_str()?;
            let uid = metadata.get("uid")?.as_str()?;
            if metadata["namespace"] != self.namespace
                || name.is_empty()
                || uid.is_empty()
                || !names.insert(name)
                || !uids.insert(uid)
                || (!item["apiVersion"].is_null() && item["apiVersion"] != version)
                || (!item["kind"].is_null() && item["kind"] != kind)
            {
                return None;
            }
        }
        self.lists.insert(resource, items.clone());
        Some(())
    }

    pub(super) fn verify(
        mut self,
        deployment: &str,
        binding: &NativePoolBinding,
        operation: ColdPoolOperation,
    ) -> Option<()> {
        let pools = self.objects::<DynamicObject>(POOL_RESOURCE)?;
        let templates = self.objects::<DynamicObject>(TEMPLATE_RESOURCE)?;
        let claims = self.objects::<DynamicObject>("sandboxclaims")?;
        let members = self.objects::<DynamicObject>("sandboxes")?;
        let pods = self.objects::<DynamicObject>("pods")?;
        let volumes = self.objects::<PersistentVolumeClaim>("persistentvolumeclaims")?;
        let (deleted_name, deleted_uid) = operation.name_uid(binding);

        let deleted = match operation {
            ColdPoolOperation::PoolDelete => &pools,
            ColdPoolOperation::TemplateDelete => &templates,
            ColdPoolOperation::MarkerPatch => return None,
        };
        if deleted.iter().any(|object| {
            object.name_any() == deleted_name || object.uid().as_deref() == Some(deleted_uid)
        }) || pools.iter().any(|pool| {
            pool.name_any() == binding.name
                || pool.uid().as_deref() == Some(binding.uid.as_str())
                || refers_to(
                    pool,
                    "/spec/sandboxTemplateRef/name",
                    &binding.template_name,
                )
        }) || templates.iter().any(|template| {
            let same_name = template.name_any() == binding.template_name;
            let same_uid = template.uid().as_deref() == Some(binding.template_uid.as_str());
            same_name != same_uid
        }) || binding.config_sha256.len() != 64
            || !binding
                .config_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return None;
        }
        for claim in &claims {
            if recorded_claim_pool(claim, binding, deployment).ok()?
                || associated(claim, binding)
                || refers_to(claim, "/spec/warmPoolRef/name", &binding.name)
                || refers_to(
                    claim,
                    "/spec/sandboxTemplateRef/name",
                    &binding.template_name,
                )
            {
                return None;
            }
        }
        if members.iter().any(|member| associated(member, binding)) {
            return None;
        }
        let retained = BTreeMap::new();
        for pod in &pods {
            if associated(pod, binding)
                || dependent_capacity(pod, &members, &retained, binding).ok()?
            {
                return None;
            }
        }
        for volume in &volumes {
            if associated(volume, binding)
                || dependent_capacity(volume, &members, &retained, binding).ok()?
            {
                return None;
            }
        }
        Some(())
    }

    fn objects<T: serde::de::DeserializeOwned>(&mut self, resource: &str) -> Option<Vec<T>> {
        serde_json::from_value(Value::Array(self.lists.remove(resource)?)).ok()
    }
}

fn refers_to(object: &DynamicObject, path: &str, name: &str) -> bool {
    object.data.pointer(path).and_then(Value::as_str) == Some(name)
}
