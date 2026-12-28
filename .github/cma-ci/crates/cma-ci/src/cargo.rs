//! Cargo and TOML adapter. Never build a package from the inspected workspace.
mod manifest;

use cma_ci_logic::{enablers, Destination, Edge, EdgeKind, Features, Site, Workspace};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Deserialize)]
struct Metadata {
    workspace_root: PathBuf,
    packages: Vec<Package>,
    workspace_members: BTreeSet<String>,
    resolve: Resolution,
}
#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    manifest_path: PathBuf,
    source: Option<String>,
    targets: Vec<Target>,
    publish: Option<Vec<String>>,
    dependencies: Vec<Dependency>,
    features: Features,
}
#[derive(Deserialize)]
struct Target {
    name: String,
    kind: Vec<String>,
    crate_types: Vec<String>,
    test: bool,
    src_path: PathBuf,
    #[serde(default, rename = "required-features")]
    required_features: Vec<String>,
}
#[derive(Deserialize)]
struct Dependency {
    name: String,
    rename: Option<String>,
    kind: Option<EdgeKind>,
    path: Option<PathBuf>,
    features: Vec<String>,
    target: Option<String>,
    optional: bool,
    uses_default_features: bool,
}
#[derive(Deserialize)]
struct Resolution {
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<Resolved>,
}
#[derive(Deserialize)]
struct Resolved {
    name: String,
    pkg: String,
    dep_kinds: Vec<Kind>,
}
#[derive(Deserialize, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Kind {
    kind: Option<EdgeKind>,
    target: Option<String>,
}

fn metadata(root: &Path, all: bool) -> Result<Metadata, String> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root)
        .args(["metadata", "--locked", "--format-version", "1"]);
    if all {
        cmd.arg("--all-features");
    }
    let result = cmd
        .output()
        .map_err(|e| format!("cannot run cargo metadata: {e}"))?;
    if !result.status.success() {
        return Err(format!("locked cargo metadata failed ({})", result.status));
    }
    let data: Metadata = serde_json::from_slice(&result.stdout).map_err(|e| e.to_string())?;
    if data.workspace_root != root {
        return Err("expected the workspace root".into());
    }
    Ok(data)
}

type ResolutionKey = (String, String, EdgeKind, Option<String>);
type Bindings = BTreeMap<ResolutionKey, String>;

impl Metadata {
    // Only bindings from members participate in declaration reconciliation.
    // Index resolved package IDs, never infer a local destination by name.
    fn bindings(&self) -> Result<Bindings, String> {
        let mut result = Bindings::new();
        for node in &self.resolve.nodes {
            if !self.workspace_members.contains(&node.id) {
                continue;
            }
            for dep in &node.deps {
                for kind in &dep.dep_kinds {
                    let key = (
                        node.id.clone(),
                        dep.name.clone(),
                        kind.kind.unwrap_or(EdgeKind::Normal),
                        kind.target.clone(),
                    );
                    if let Some(id) = result.insert(key, dep.pkg.clone()) {
                        if id != dep.pkg
                            || (node.id == dep.pkg
                                && kind.kind == Some(EdgeKind::Dev)
                                && kind.target.is_none())
                        {
                            return Err(format!("ambiguous resolution for {}", dep.name));
                        }
                    }
                }
            }
        }
        Ok(result)
    }
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("cannot resolve manifest path: {e}"))
}

fn describe(root: &Path, defaults: &Metadata, all: &Metadata) -> Result<Workspace, String> {
    if defaults.workspace_members != all.workspace_members {
        return Err("workspace membership changed between resolutions".into());
    }
    let mut regular = defaults.bindings()?;
    let mut full = all.bindings()?;
    let mut workspace = Workspace::default();
    let inherited = manifest::Inherited::read(root)?;
    let mut members = BTreeMap::new();
    let mut local = BTreeMap::new();
    for package in all.packages.iter().filter(|p| p.source.is_none()) {
        let path = canonical(&package.manifest_path)?;
        local.insert(package.id.as_str(), path.clone());
        if !all.workspace_members.contains(&package.id) {
            continue;
        }
        if !path.starts_with(root) {
            return Err(format!("member {} escapes the workspace", package.name));
        }
        let relative = path
            .strip_prefix(root.parent().ok_or("workspace has no parent")?)
            .map_err(|e| e.to_string())?
            .to_str()
            .ok_or("invalid manifest path")?
            .replace('\\', "/");
        if path.starts_with(root.join("tests/integration")) {
            let dir = path.parent().ok_or("missing test directory")?;
            if package
                .publish
                .as_ref()
                .is_none_or(|registries| !registries.is_empty())
                || package.targets.is_empty()
                || package.targets.iter().any(|target| {
                    target.kind != ["test"]
                        || target.crate_types != ["bin"]
                        || !target.test
                        || !target.required_features.is_empty()
                        || !canonical(&target.src_path)
                            .is_ok_and(|src| src.is_file() && src.starts_with(dir))
                })
            {
                return Err(format!(
                    "invalid integration test targets in {}",
                    package.name
                ));
            }
            workspace.test_suites.insert(package.name.clone());
        }
        if workspace
            .packages
            .insert(package.name.clone(), relative)
            .is_some()
            || members.insert(path, package).is_some()
        {
            return Err(format!("duplicate member {}", package.name));
        }
        workspace
            .features
            .insert(package.name.clone(), package.features.clone());
    }
    if members.len() != all.workspace_members.len() {
        return Err("missing local member record".into());
    }

    for (file, pkg) in &members {
        let manifest = workspace
            .packages
            .get(&pkg.name)
            .ok_or("missing manifest")?;
        let mut source = manifest::Manifest::read(file, root, &inherited)?;
        for dep in &pkg.dependencies {
            let declaration = source.take(dep).map_err(|e| format!("{manifest}: {e}"))?;
            let alias = dep.rename.as_ref().unwrap_or(&dep.name);
            let declared = declaration.path.as_deref().map(canonical).transpose()?;
            let cargo_path = dep
                .path
                .as_ref()
                .map(|path| canonical(&path.join("Cargo.toml")))
                .transpose()?;
            if declared != cargo_path {
                return Err(format!("{manifest}: inconsistent path for {alias}"));
            }
            let kind = dep.kind.unwrap_or(EdgeKind::Normal);
            let self_dev = kind == EdgeKind::Dev
                && declaration.literal_dot
                && dep.target.is_none()
                && declared.as_ref() == Some(file);
            let library = declared
                .as_ref()
                .and_then(|p| members.get(p))
                .and_then(|p| {
                    p.targets.iter().find(|t| {
                        t.kind
                            .iter()
                            .any(|k| matches!(k.as_str(), "lib" | "rlib" | "dylib" | "proc-macro"))
                    })
                });
            // Cargo uses the library target on a self-edge even when the
            // declaration is renamed. Only the resolution key changes.
            let aliased_self =
                self_dev && dep.rename.is_some() && !dep.optional && dep.name == pkg.name;
            let crate_name = if aliased_self {
                let target = library.ok_or("missing library target for aliased self dependency")?;
                let binding = target.name.replace('-', "_");
                let candidates = pkg.dependencies.iter().filter(|other| {
                    other.kind == Some(EdgeKind::Dev)
                        && other.target.is_none()
                        && (other.name == pkg.name
                            || other
                                .rename
                                .as_ref()
                                .unwrap_or(&other.name)
                                .replace('-', "_")
                                == binding)
                });
                if candidates.count() != 1 {
                    return Err(format!("ambiguous resolution for {alias}"));
                }
                binding
            } else {
                dep.rename
                    .as_ref()
                    .or_else(|| library.map(|t| &t.name))
                    .unwrap_or(&dep.name)
                    .replace('-', "_")
            };
            let key = (pkg.id.clone(), crate_name, kind, dep.target.clone());
            let default_id = regular.remove(&key);
            let full_id = full.remove(&key);
            if aliased_self
                && (default_id.as_ref() != Some(&pkg.id) || full_id.as_ref() != Some(&pkg.id))
            {
                return Err(format!("inconsistent self resolution for {alias}"));
            }
            if default_id.is_some() && default_id != full_id {
                return Err(format!("inconsistent resolution for {alias}"));
            }
            // A patch can resolve a registry declaration to a local package.
            let resolved_path = full_id.as_deref().and_then(|id| local.get(id));
            if declared.is_some() && full_id.is_some() && declared.as_ref() != resolved_path {
                return Err(format!("resolution does not match the path for {alias}"));
            }
            let destination = match declared.as_ref().or(resolved_path) {
                Some(path) if !path.starts_with(root) => Destination::OutsideWorkspace,
                Some(path) => match members.get(path) {
                    None => Destination::NonMember,
                    Some(dest) if dest.name == dep.name => Destination::Member,
                    _ => return Err(format!("package name mismatch for {alias}")),
                },
                None if workspace.packages.contains_key(&dep.name) => {
                    return Err(format!("external dependency shadows {}", dep.name))
                }
                None => Destination::ThirdParty,
            };
            if destination == Destination::Member && full_id.is_none() && !self_dev {
                return Err(format!(
                    "unresolved local declaration {manifest}:{}",
                    declaration.line
                ));
            }
            let site = Site {
                from: pkg.name.clone(),
                to: dep.name.clone(),
                kind,
                manifest: manifest.clone(),
                line: declaration.line,
                target: dep.target.clone(),
                alias: dep.rename.clone(),
                optional: dep.optional,
                enabled_by: if dep.optional {
                    enablers(&pkg.features, alias)
                } else {
                    vec![]
                },
                requested: dep.features.clone(),
                no_default_features: !dep.uses_default_features,
            };
            workspace.edges.push(Edge {
                site,
                destination,
                resolved: default_id.is_some(),
                all_features: full_id.is_some(),
                literal_self_dev: self_dev,
            });
        }
        source.finish().map_err(|e| format!("{manifest}: {e}"))?;
    }
    if regular
        .values()
        .chain(full.values())
        .any(|id| local.contains_key(id.as_str()))
    {
        return Err("resolved local dependency lacks a matching declaration".into());
    }
    Ok(workspace)
}

pub fn read_workspace(root: &Path) -> Result<Workspace, String> {
    let root = canonical(root)?;
    let defaults = metadata(&root, false)?;
    let all = metadata(&root, true)?;
    describe(&root, &defaults, &all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_dev_declaration_cannot_disappear_from_report() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../api")
            .canonicalize()
            .unwrap();
        let defaults = metadata(&root, false).unwrap();
        let mut all = metadata(&root, true).unwrap();
        let owner = all
            .packages
            .iter_mut()
            .find(|p| {
                all.workspace_members.contains(&p.id)
                    && p.dependencies
                        .iter()
                        .any(|dep| dep.kind == Some(EdgeKind::Dev) && dep.path.is_some())
            })
            .unwrap();
        let index = owner
            .dependencies
            .iter()
            .position(|dep| dep.kind == Some(EdgeKind::Dev) && dep.path.is_some())
            .unwrap();
        owner.dependencies.remove(index);
        let error = describe(&root, &defaults, &all).unwrap_err();
        assert!(
            error.contains("declaration missing from Cargo metadata"),
            "{error}"
        );
    }
}
