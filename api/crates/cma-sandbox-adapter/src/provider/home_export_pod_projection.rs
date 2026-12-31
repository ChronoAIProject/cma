use std::collections::BTreeMap;

use k8s_openapi::{
    api::core::v1::{
        Container, DownwardAPIVolumeFile, DownwardAPIVolumeSource, EmptyDirVolumeSource, EnvVar,
        EnvVarSource, ObjectFieldSelector, PersistentVolumeClaimVolumeSource, PodSecurityContext,
        PodSpec, ResourceRequirements, SecurityContext, Volume, VolumeMount,
    },
    apimachinery::pkg::api::resource::Quantity,
};

use super::home_export_job_shape::ExportShapeField;

struct Shape<'a>(Vec<ExportShapeField<'a>>);

impl<'a> Shape<'a> {
    // formal: no decision — Project the borrowed text as a tagged field.
    fn text(&mut self, value: &'a str) {
        self.0.push(ExportShapeField::Text(value));
    }

    // formal: no decision — Project the actual option tag and every field of the present value.
    fn option<T>(&mut self, value: Option<T>, project: impl FnOnce(&mut Self, T)) {
        self.0.push(ExportShapeField::Presence(value.is_some()));
        if let Some(value) = value {
            project(self, value);
        }
    }

    // formal: no decision — Carry the optional Kubernetes boolean.
    fn flag(&mut self, value: Option<bool>) {
        self.option(value, |shape, value| {
            shape.0.push(ExportShapeField::Flag(value))
        });
    }

    // formal: no decision — Carry the optional Kubernetes integer.
    fn number(&mut self, value: Option<i64>) {
        self.option(value, |shape, value| {
            shape.0.push(ExportShapeField::Number(value))
        });
    }

    // formal: no decision — Carry the optional Kubernetes text.
    fn text_option(&mut self, value: Option<&'a str>) {
        self.option(value, Self::text);
    }

    // formal: no decision — Project the actual option, list length and each entry in order.
    fn list<T: 'a>(&mut self, values: Option<&'a [T]>, project: impl Fn(&mut Self, &'a T)) {
        self.option(values, |shape, values| {
            shape.0.push(ExportShapeField::Count(values.len()));
            for value in values {
                project(shape, value);
            }
        });
    }

    // formal: no decision — Borrow each original text entry in order.
    fn strings(&mut self, values: Option<&'a [String]>) {
        self.list(values, |shape, value| shape.text(value));
    }

    // formal: no decision — Record the presence of the original non-template field.
    fn omitted(&mut self, present: bool) {
        self.0.push(ExportShapeField::UnsupportedPresence(present));
    }

    // formal: no decision — Borrow both Kubernetes object field selector strings.
    fn object_field(&mut self, value: &'a ObjectFieldSelector) {
        self.text_option(value.api_version.as_deref());
        self.text(&value.field_path);
    }

    // formal: no decision — Project the original ordered map keys and exact Quantity strings.
    fn quantity_map(&mut self, values: Option<&'a BTreeMap<String, Quantity>>) {
        self.option(values, |shape, values| {
            shape.0.push(ExportShapeField::Count(values.len()));
            for (key, value) in values {
                shape.text(key);
                shape.text(&value.0);
            }
        });
    }

    // formal: no decision — Project the actual resource requests, limits and claim presence.
    fn resource_requirements(&mut self, resources: &'a ResourceRequirements) {
        self.omitted(resources.claims.is_some());
        self.quantity_map(resources.limits.as_ref());
        self.quantity_map(resources.requests.as_ref());
    }

    // formal: no decision — Borrow both environment values and all optional source observations.
    fn env(&mut self, variable: &'a EnvVar) {
        self.text(&variable.name);
        self.text_option(variable.value.as_deref());
        self.option(variable.value_from.as_ref(), |shape, source| {
            let EnvVarSource {
                config_map_key_ref,
                field_ref,
                resource_field_ref,
                secret_key_ref,
            } = source;
            shape.omitted(config_map_key_ref.is_some());
            shape.option(field_ref.as_ref(), Self::object_field);
            shape.omitted(resource_field_ref.is_some());
            shape.omitted(secret_key_ref.is_some());
        });
    }

    // formal: no decision — Borrow every original volume mount field.
    fn mount(&mut self, mount: &'a VolumeMount) {
        let VolumeMount {
            mount_path,
            mount_propagation,
            name,
            read_only,
            recursive_read_only,
            sub_path,
            sub_path_expr,
        } = mount;
        self.text(mount_path);
        self.text_option(mount_propagation.as_deref());
        self.text(name);
        self.flag(*read_only);
        self.text_option(recursive_read_only.as_deref());
        self.text_option(sub_path.as_deref());
        self.text_option(sub_path_expr.as_deref());
    }

    // formal: no decision — Project all container security values and option tags.
    fn container_security(&mut self, security: &'a SecurityContext) {
        let SecurityContext {
            allow_privilege_escalation,
            app_armor_profile,
            capabilities,
            privileged,
            proc_mount,
            read_only_root_filesystem,
            run_as_group,
            run_as_non_root,
            run_as_user,
            se_linux_options,
            seccomp_profile,
            windows_options,
        } = security;
        self.flag(*allow_privilege_escalation);
        self.omitted(app_armor_profile.is_some());
        self.option(capabilities.as_ref(), |shape, caps| {
            shape.strings(caps.add.as_deref());
            shape.strings(caps.drop.as_deref());
        });
        self.flag(*privileged);
        self.text_option(proc_mount.as_deref());
        self.flag(*read_only_root_filesystem);
        self.number(*run_as_group);
        self.flag(*run_as_non_root);
        self.number(*run_as_user);
        self.omitted(se_linux_options.is_some());
        self.option(seccomp_profile.as_ref(), |shape, profile| {
            shape.text(&profile.type_);
            shape.text_option(profile.localhost_profile.as_deref());
        });
        self.omitted(windows_options.is_some());
    }

    // formal: no decision — Project every typed container member in fixed order.
    fn container(&mut self, container: &'a Container) {
        let Container {
            args,
            command,
            env,
            env_from,
            image,
            image_pull_policy,
            lifecycle,
            liveness_probe,
            name,
            ports,
            readiness_probe,
            resize_policy,
            resources,
            restart_policy,
            security_context,
            startup_probe,
            stdin,
            stdin_once,
            termination_message_path,
            termination_message_policy,
            tty,
            volume_devices,
            volume_mounts,
            working_dir,
        } = container;
        self.strings(args.as_deref());
        self.strings(command.as_deref());
        self.list(env.as_deref(), Self::env);
        self.omitted(env_from.is_some());
        self.text_option(image.as_deref());
        self.text_option(image_pull_policy.as_deref());
        self.omitted(lifecycle.is_some());
        self.omitted(liveness_probe.is_some());
        self.text(name);
        self.omitted(ports.is_some());
        self.omitted(readiness_probe.is_some());
        self.omitted(resize_policy.is_some());
        self.option(resources.as_ref(), Self::resource_requirements);
        self.text_option(restart_policy.as_deref());
        self.option(security_context.as_ref(), Self::container_security);
        self.omitted(startup_probe.is_some());
        self.flag(*stdin);
        self.flag(*stdin_once);
        self.text_option(termination_message_path.as_deref());
        self.text_option(termination_message_policy.as_deref());
        self.flag(*tty);
        self.omitted(volume_devices.is_some());
        self.list(volume_mounts.as_deref(), Self::mount);
        self.text_option(working_dir.as_deref());
    }

    // formal: no decision — Borrow the original downward API file fields and source observations.
    fn downward_file(&mut self, field: &'a DownwardAPIVolumeFile) {
        self.option(field.field_ref.as_ref(), Self::object_field);
        self.number(field.mode.map(i64::from));
        self.text(&field.path);
        self.omitted(field.resource_field_ref.is_some());
    }

    // formal: no decision — Project the original mode and ordered downward API files.
    fn downward_api(&mut self, source: &'a DownwardAPIVolumeSource) {
        self.number(source.default_mode.map(i64::from));
        self.list(source.items.as_deref(), Self::downward_file);
    }

    // formal: no decision — Borrow both original empty-directory fields.
    fn empty_dir(&mut self, source: &'a EmptyDirVolumeSource) {
        self.text_option(source.medium.as_deref());
        self.text_option(
            source
                .size_limit
                .as_ref()
                .map(|quantity| quantity.0.as_str()),
        );
    }

    // formal: no decision — Borrow the exact claim name and read-only value.
    fn claim(&mut self, source: &'a PersistentVolumeClaimVolumeSource) {
        self.text(&source.claim_name);
        self.flag(source.read_only);
    }

    // formal: no decision — Project the supported volume source fields and all other source presence observations.
    fn volume(&mut self, volume: &'a Volume) {
        let Volume {
            aws_elastic_block_store,
            azure_disk,
            azure_file,
            cephfs,
            cinder,
            config_map,
            csi,
            downward_api,
            empty_dir,
            ephemeral,
            fc,
            flex_volume,
            flocker,
            gce_persistent_disk,
            git_repo,
            glusterfs,
            host_path,
            image,
            iscsi,
            name,
            nfs,
            persistent_volume_claim,
            photon_persistent_disk,
            portworx_volume,
            projected,
            quobyte,
            rbd,
            scale_io,
            secret,
            storageos,
            vsphere_volume,
        } = volume;
        self.text(name);
        self.option(downward_api.as_ref(), Self::downward_api);
        self.option(empty_dir.as_ref(), Self::empty_dir);
        self.option(persistent_volume_claim.as_ref(), Self::claim);
        for present in [
            aws_elastic_block_store.is_some(),
            azure_disk.is_some(),
            azure_file.is_some(),
            cephfs.is_some(),
            cinder.is_some(),
            config_map.is_some(),
            csi.is_some(),
            ephemeral.is_some(),
            fc.is_some(),
            flex_volume.is_some(),
            flocker.is_some(),
            gce_persistent_disk.is_some(),
            git_repo.is_some(),
            glusterfs.is_some(),
            host_path.is_some(),
            image.is_some(),
            iscsi.is_some(),
            nfs.is_some(),
            photon_persistent_disk.is_some(),
            portworx_volume.is_some(),
            projected.is_some(),
            quobyte.is_some(),
            rbd.is_some(),
            scale_io.is_some(),
            secret.is_some(),
            storageos.is_some(),
            vsphere_volume.is_some(),
        ] {
            self.omitted(present);
        }
    }

    // formal: no decision — Project the typed Pod security settings and every option tag.
    fn pod_security(&mut self, security: &'a PodSecurityContext) {
        let PodSecurityContext {
            app_armor_profile,
            fs_group,
            fs_group_change_policy,
            run_as_group,
            run_as_non_root,
            run_as_user,
            se_linux_change_policy,
            se_linux_options,
            seccomp_profile,
            supplemental_groups,
            supplemental_groups_policy,
            sysctls,
            windows_options,
        } = security;
        self.omitted(app_armor_profile.is_some());
        self.number(*fs_group);
        self.text_option(fs_group_change_policy.as_deref());
        self.number(*run_as_group);
        self.flag(*run_as_non_root);
        self.number(*run_as_user);
        self.text_option(se_linux_change_policy.as_deref());
        self.omitted(se_linux_options.is_some());
        self.option(seccomp_profile.as_ref(), |shape, profile| {
            shape.text(&profile.type_);
            shape.text_option(profile.localhost_profile.as_deref());
        });
        self.omitted(supplemental_groups.is_some());
        self.text_option(supplemental_groups_policy.as_deref());
        self.omitted(sysctls.is_some());
        self.omitted(windows_options.is_some());
    }
}

// Project exactly the five existing nested comparisons. The manifest leaves unsupported
// resource sources and optional credentials empty, so presence of any of them refuses.
// formal: no decision — Project each original ordered provider shape without choosing whether to admit it.
pub(super) fn export_pod_shape(spec: &PodSpec) -> Vec<ExportShapeField<'_>> {
    let mut shape = Shape(Vec::new());
    shape.0.push(ExportShapeField::Count(spec.containers.len()));
    for container in &spec.containers {
        shape.container(container);
    }
    shape.list(spec.init_containers.as_deref(), Shape::container);
    shape.list(spec.volumes.as_deref(), Shape::volume);
    shape.option(spec.security_context.as_ref(), Shape::pod_security);
    shape.option(spec.node_selector.as_ref(), |shape, selectors| {
        shape.0.push(ExportShapeField::Count(selectors.len()));
        for (key, value) in selectors {
            shape.text(key);
            shape.text(value);
        }
    });
    shape.0
}
