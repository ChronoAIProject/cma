//! Architecture decisions over Cargo observations. No ambient inputs.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod features;
pub use features::{enablers, Features};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EdgeKind {
    Normal,
    Dev,
    Build,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
    pub manifest: String,
    pub line: usize,
    pub target: Option<String>,
    pub alias: Option<String>,
    #[serde(default)]
    pub optional: bool,
    /// Local features which enable this optional dependency.
    #[serde(default)]
    pub enabled_by: Vec<String>,
    /// Features requested on the dependency itself.
    #[serde(default)]
    pub requested: Vec<String>,
    #[serde(default)]
    pub no_default_features: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Destination {
    Member,
    OutsideWorkspace,
    NonMember,
    ThirdParty,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Edge {
    #[serde(flatten)]
    pub site: Site,
    pub destination: Destination,
    /// Present in the default locked resolution, as distinct from declared.
    pub resolved: bool,
    pub all_features: bool,
    pub literal_self_dev: bool,
}

#[derive(Debug, Default)]
pub struct Workspace {
    /// Package name to repository-relative manifest.
    pub packages: BTreeMap<String, String>,
    pub edges: Vec<Edge>,
    pub features: BTreeMap<String, Features>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Service {
    AgentManager,
    EventGateway,
    Runtime,
    Shared,
    Tool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub manifest: String,
    pub service: Service,
    pub layer: String,
    /// Stable IDs. Only consulted outside the ranked layer graph.
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
    #[serde(default)]
    pub schema_gate: Option<String>,
    #[serde(default)]
    pub leaf: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Known {
    pub rule: String,
    pub path: Vec<Site>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub schema_version: u32,
    pub packages: Vec<Package>,
    pub directions: BTreeMap<String, Vec<String>>,
    pub isolated_services: Vec<[Service; 2]>,
    pub runtime_wire: Vec<String>,
    pub schema_prefixes: Vec<String>,
    /// Reserved for future packages. This graph report does not check effects.
    #[serde(default)]
    pub no_io_classes: Vec<NoIoClass>,
    #[serde(default)]
    pub known: Vec<Known>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum NoIoClass {
    PureRules,
    ContractType,
}

#[derive(Debug, Serialize)]
pub struct Violation {
    pub rule: &'static str,
    pub from: String,
    pub to: String,
    pub path: Vec<Site>,
    pub known: bool,
}

#[derive(Default, Debug, Serialize)]
pub struct Counts {
    pub normal: usize,
    pub dev: usize,
    pub build: usize,
}

fn counts<'a>(edges: impl Iterator<Item = &'a Edge> + Clone) -> Counts {
    Counts {
        normal: edges
            .clone()
            .filter(|e| e.site.kind == EdgeKind::Normal)
            .count(),
        dev: edges
            .clone()
            .filter(|e| e.site.kind == EdgeKind::Dev)
            .count(),
        build: edges.filter(|e| e.site.kind == EdgeKind::Build).count(),
    }
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub packages: usize,
    pub edges: usize,
    pub declared: Counts,
    pub resolved: Counts,
    pub all_features: Counts,
    pub known: usize,
    pub new: usize,
    pub passes_transition: bool,
    pub conforms: bool,
}

#[derive(Debug, Serialize)]
pub struct Report<'a> {
    pub summary: Summary,
    pub missing_policy: Vec<&'a str>,
    pub edges: Vec<&'a Edge>,
    pub violations: Vec<Violation>,
}

type Rows<'a> = BTreeMap<&'a str, &'a Package>;
type Graph<'a> = BTreeMap<&'a str, Vec<&'a Edge>>;

impl Policy {
    fn index(&self, workspace: &Workspace) -> Result<Rows<'_>, String> {
        if self.schema_version != 1 {
            return Err("unsupported policy schema".into());
        }
        let mut rows = Rows::new();
        let mut ids = BTreeSet::new();
        for row in &self.packages {
            if row.id.is_empty()
                || row.layer.is_empty()
                || !ids.insert(&row.id)
                || rows.insert(&row.name, row).is_some()
            {
                return Err(format!(
                    "invalid or duplicate policy identity for {}",
                    row.name
                ));
            }
            if workspace.packages.get(&row.name) != Some(&row.manifest) {
                return Err(format!("stale policy manifest for {}", row.name));
            }
        }
        for id in self
            .packages
            .iter()
            .flat_map(|p| &p.allow)
            .chain(&self.runtime_wire)
        {
            if !ids.contains(id) {
                return Err(format!("unknown policy ID {id}"));
            }
        }
        if self
            .directions
            .values()
            .flatten()
            .any(|layer| !self.directions.contains_key(layer))
        {
            return Err("unknown layer in directions".into());
        }
        Ok(rows)
    }

    // These boundaries apply even through an otherwise permitted intermediary.
    fn boundary(&self, from: &Package, to: &Package) -> Option<&'static str> {
        if self.isolated_services.iter().any(|[a, b]| {
            (*a == from.service && *b == to.service) || (*b == from.service && *a == to.service)
        }) {
            return Some("service-isolation");
        }
        if to.service == Service::Runtime
            || (from.service == Service::Runtime
                && (to.service != Service::Shared || !self.runtime_wire.contains(&to.id)))
        {
            return Some("runtime-isolation");
        }
        if let Some(allowed) = self.directions.get(&from.layer) {
            if self.directions.contains_key(&to.layer)
                && (from.layer == to.layer || !allowed.contains(&to.layer))
            {
                return Some("layer-direction");
            }
        }
        None
    }

    fn direct(&self, from: &Package, to: &Package) -> Option<&'static str> {
        if let Some(rule) = self.boundary(from, to) {
            return Some(rule);
        }
        if self
            .directions
            .get(&from.layer)
            .is_some_and(|layers| layers.contains(&to.layer))
            || from.allow.contains(&to.id)
        {
            return None;
        }
        Some(if from.service == Service::EventGateway {
            "gateway-tier"
        } else {
            "helper-edge"
        })
    }

    fn violation(&self, rule: &'static str, path: Vec<Site>) -> Option<Violation> {
        let from = path.first()?.from.clone();
        let to = path.last()?.to.clone();
        let known = self.known.iter().any(|k| k.rule == rule && k.path == path);
        Some(Violation {
            rule,
            from,
            to,
            path,
            known,
        })
    }
}

// Traverse from each declaration separately. A known dev site cannot shadow a
// new normal site. FIFO visits give a shortest witness per entry and endpoint.
// Stop reporting beyond the first forbidden boundary on a route. Keep walking
// for cycles even when the first edge itself is forbidden.
fn walk(
    first: &Edge,
    graph: &Graph<'_>,
    rows: &Rows<'_>,
    policy: &Policy,
    out: &mut Vec<Violation>,
) {
    let Some(root) = rows.get(first.site.from.as_str()) else {
        return;
    };
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::from([(first, Vec::new(), false)]);
    while let Some((edge, mut path, blocked)) = queue.pop_front() {
        let Some(to) = rows.get(edge.site.to.as_str()) else {
            continue;
        };
        path.push(edge.site.clone());
        // An exact baseline prefix and a new route to the same vertex must
        // remain distinct. Otherwise a second kind on a later hop is hidden.
        let prefix = policy
            .known
            .iter()
            .position(|entry| entry.path.starts_with(&path));
        if !seen.insert((to.id.as_str(), blocked, prefix)) {
            continue;
        }
        if root.id == to.id {
            // Only report the rotation starting at the smallest name.
            if path.iter().all(|s| root.name <= s.from) {
                out.extend(policy.violation("cycle", path));
            }
            continue;
        }
        let rule = if path.len() == 1 {
            policy.direct(root, to)
        } else {
            policy.boundary(root, to)
        };
        if !blocked {
            if let Some(rule) = rule {
                out.extend(policy.violation(rule, path.clone()));
            }
        }
        let blocked = blocked || policy.boundary(root, to).is_some();
        for &next in graph.get(to.name.as_str()).into_iter().flatten() {
            queue.push_back((next, path.clone(), blocked));
        }
    }
}

pub fn evaluate<'a>(workspace: &'a Workspace, policy: &Policy) -> Result<Report<'a>, String> {
    let rows = policy.index(workspace)?;
    let missing_policy: Vec<_> = workspace
        .packages
        .keys()
        .map(String::as_str)
        .filter(|name| !rows.contains_key(name))
        .collect();
    let mut edges: Vec<_> = workspace
        .edges
        .iter()
        .filter(|e| e.destination != Destination::ThirdParty)
        .collect();
    edges.sort();
    let mut violations = Vec::new();
    let mut graph = Graph::new();
    for edge in &edges {
        let s = &edge.site;
        if workspace.packages.get(&s.from) != Some(&s.manifest) || s.line == 0 {
            return Err(format!("invalid declaration in {}", s.from));
        }
        let rule = match edge.destination {
            Destination::OutsideWorkspace => "path-outside-workspace",
            Destination::NonMember => "path-non-member",
            Destination::Member => {
                if !workspace.packages.contains_key(&s.to) {
                    return Err(format!("unknown member {}", s.to));
                }
                let exempt = edge.literal_self_dev
                    && s.target.is_none()
                    && s.kind == EdgeKind::Dev
                    && s.from == s.to
                    && rows
                        .get(s.from.as_str())
                        .is_some_and(|p| p.service == Service::EventGateway);
                if !exempt {
                    graph.entry(&s.from).or_default().push(edge);
                }
                continue;
            }
            Destination::ThirdParty => continue,
        };
        violations.extend(policy.violation(rule, vec![s.clone()]));
    }
    for edge in graph.values().flatten() {
        walk(edge, &graph, &rows, policy, &mut violations);
    }
    features::check(workspace, policy, &mut violations);
    violations.sort_by(|a, b| (a.rule, &a.path).cmp(&(b.rule, &b.path)));
    let known = violations.iter().filter(|v| v.known).count();
    let new = violations.len().saturating_sub(known);
    let summary = Summary {
        packages: workspace.packages.len(),
        edges: edges.len(),
        declared: counts(edges.iter().copied()),
        resolved: counts(edges.iter().copied().filter(|e| e.resolved)),
        all_features: counts(edges.iter().copied().filter(|e| e.all_features)),
        known,
        new,
        passes_transition: new == 0 && missing_policy.is_empty(),
        conforms: violations.is_empty() && missing_policy.is_empty(),
    };
    Ok(Report {
        summary,
        missing_policy,
        edges,
        violations,
    })
}

#[cfg(test)]
mod tests;
