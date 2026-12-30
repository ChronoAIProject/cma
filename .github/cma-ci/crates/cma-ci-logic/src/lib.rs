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
    /// Unpublished packages containing only enabled integration test targets.
    pub test_suites: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DirectEdgeRule {
    HelperEdge,
    GatewayTier,
}

impl DirectEdgeRule {
    fn as_str(self) -> &'static str {
        match self {
            Self::HelperEdge => "helper-edge",
            Self::GatewayTier => "gateway-tier",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServicePolicy {
    pub direct_edge_rule: DirectEdgeRule,
    /// Exact untargeted, literal self dev-declarations left out of the graph.
    #[serde(default)]
    pub allowed_self_dev: Vec<Site>,
}

fn protected_role(name: &str) -> bool {
    matches!(name, "runtime" | "shared" | "tool" | "integration")
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub manifest: String,
    pub service: String,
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
    pub isolated_services: Vec<[String; 2]>,
    #[serde(default)]
    pub services: BTreeMap<String, ServicePolicy>,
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
    fn knows_service(&self, name: &str) -> bool {
        protected_role(name) || self.services.contains_key(name)
    }

    fn index(&self, workspace: &Workspace) -> Result<Rows<'_>, String> {
        if self.schema_version != 1 {
            return Err("unsupported policy schema".into());
        }
        for name in self.services.keys() {
            // The workspace charter spells the protected tool role "tooling".
            if protected_role(name)
                || name == "tooling"
                || !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                || !name.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'_' | b'-')
                })
            {
                return Err(format!("invalid policy service name {name:?}"));
            }
        }
        for name in self.isolated_services.iter().flatten() {
            if !self.knows_service(name) {
                return Err(format!("unknown service {name:?} in isolated_services"));
            }
        }
        if let Some(unknown) = workspace
            .test_suites
            .iter()
            .find(|name| !workspace.packages.contains_key(*name))
        {
            return Err(format!("unknown test package {unknown}"));
        }
        let mut rows = Rows::new();
        let mut ids = BTreeSet::new();
        let mut suite_ids = BTreeSet::new();
        let mut runtime_ids = BTreeSet::new();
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
            if !self.knows_service(&row.service) {
                return Err(format!(
                    "unknown service {:?} for {}",
                    row.service, row.name
                ));
            }
            let suite = row.service == "integration";
            if suite != (row.layer == "integration")
                || suite != workspace.test_suites.contains(&row.name)
            {
                return Err(format!("invalid integration test role for {}", row.name));
            }
            if suite {
                suite_ids.insert(&row.id);
            }
            if row.service == "runtime" {
                runtime_ids.insert(&row.id);
            }
            if workspace.packages.get(&row.name) != Some(&row.manifest) {
                return Err(format!("stale policy manifest for {}", row.name));
            }
        }
        for (name, service) in &self.services {
            let mut declarations = BTreeSet::new();
            for site in &service.allowed_self_dev {
                let owned = rows
                    .get(site.from.as_str())
                    .is_some_and(|row| row.service == *name && row.manifest == site.manifest);
                if !owned
                    || site.from != site.to
                    || site.kind != EdgeKind::Dev
                    || site.target.is_some()
                    || site.line == 0
                    || site.alias.as_ref().is_some_and(String::is_empty)
                    || site.optional
                    || !site.enabled_by.is_empty()
                    || !declarations.insert(site)
                {
                    return Err(format!(
                        "invalid or duplicate self dev-dependency exemption for {name:?} at {}:{}",
                        site.manifest, site.line
                    ));
                }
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
            if suite_ids.contains(id) {
                return Err(format!("test package cannot be allowed: {id}"));
            }
        }
        for row in self.packages.iter().filter(|p| p.service == "integration") {
            if let Some(id) = row.allow.iter().find(|id| runtime_ids.contains(id)) {
                return Err(format!(
                    "integration test package cannot allow runtime {id}"
                ));
            }
        }
        if self.directions.contains_key("integration") {
            return Err("integration layer cannot appear in directions".into());
        }
        if self
            .directions
            .values()
            .flatten()
            .any(|layer| !self.directions.contains_key(layer))
        {
            return Err("unknown layer in directions".into());
        }
        for (layer, successors) in &self.directions {
            let mut pending: Vec<_> = successors.iter().collect();
            let mut visited = BTreeSet::new();
            while let Some(next) = pending.pop() {
                if next == layer {
                    return Err("cyclic layer in directions".into());
                }
                if visited.insert(next) {
                    pending.extend(self.directions.get(next).into_iter().flatten());
                }
            }
        }
        Ok(rows)
    }

    fn allows_direction(&self, from: &Package, to: &Package) -> bool {
        self.directions
            .get(&from.layer)
            .is_some_and(|layers| layers.contains(&to.layer))
    }

    // These boundaries apply even through an otherwise permitted intermediary.
    fn boundary(&self, from: &Package, to: &Package, ranked_chain: bool) -> Option<&'static str> {
        if self.isolated_services.iter().any(|[a, b]| {
            (*a == from.service && *b == to.service) || (*b == from.service && *a == to.service)
        }) {
            return Some("service-isolation");
        }
        if to.service == "runtime"
            || (from.service == "runtime"
                && (to.service != "shared" || !self.runtime_wire.contains(&to.id)))
        {
            return Some("runtime-isolation");
        }
        if let Some(allowed) = self.directions.get(&from.layer) {
            if self.directions.contains_key(&to.layer)
                && (from.layer == to.layer || (!ranked_chain && !allowed.contains(&to.layer)))
            {
                return Some("layer-direction");
            }
        }
        None
    }

    fn direct(&self, from: &Package, to: &Package) -> Option<&'static str> {
        if let Some(rule) = self.boundary(from, to, false) {
            return Some(rule);
        }
        if self.allows_direction(from, to) || from.allow.contains(&to.id) {
            return None;
        }
        Some(
            self.services
                .get(&from.service)
                .map_or(DirectEdgeRule::HelperEdge, |service| {
                    service.direct_edge_rule
                })
                .as_str(),
        )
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

type KnownValid<'a> = BTreeMap<(&'a str, &'static str), BTreeSet<&'a [Site]>>;

fn reconstruct_path(parents: &[(Option<usize>, &Site)], mut idx: usize) -> Vec<Site> {
    let mut rev = Vec::new();
    while let Some(&(prev, site)) = parents.get(idx) {
        rev.push(site.clone());
        let Some(parent) = prev else {
            break;
        };
        idx = parent;
    }
    rev.reverse();
    rev
}

fn is_simple_spur(spur: &[Site]) -> bool {
    let mut seen = BTreeSet::new();
    spur.iter().all(|site| seen.insert(site.to.as_str()))
}

struct Search<'a> {
    graph: &'a Graph<'a>,
    rows: &'a Rows<'a>,
    policy: &'a Policy,
    root: &'a Package,
}

impl<'a> Search<'a> {
    fn validate_known(&self, first: &Edge) -> KnownValid<'a> {
        let has_edge = |site: &Site| {
            self.graph
                .get(site.from.as_str())
                .is_some_and(|edges| edges.iter().any(|edge| edge.site == *site))
        };
        let mut valid: KnownValid<'a> = BTreeMap::new();
        for entry in &self.policy.known {
            if entry.path.first() != Some(&first.site) {
                continue;
            }
            if entry.rule == "cycle" {
                let mut visited = BTreeSet::new();
                let mut cur = self.root;
                let mut ok = true;
                for site in &entry.path {
                    if site.from != cur.name
                        || self.root.name > site.from
                        || !visited.insert(cur.id.as_str())
                        || !has_edge(site)
                    {
                        ok = false;
                        break;
                    }
                    let Some(next) = self.rows.get(site.to.as_str()) else {
                        ok = false;
                        break;
                    };
                    cur = next;
                }
                if ok && cur.id == self.root.id {
                    valid
                        .entry((self.root.id.as_str(), "cycle"))
                        .or_default()
                        .insert(entry.path.as_slice());
                }
                continue;
            }
            let mut visited = BTreeSet::from([self.root.id.as_str()]);
            let mut ranked_chain = true;
            let mut prev = self.root;
            for (idx, site) in entry.path.iter().enumerate() {
                if site.from != prev.name || !has_edge(site) {
                    break;
                }
                let Some(to) = self.rows.get(site.to.as_str()) else {
                    break;
                };
                if !visited.insert(to.id.as_str()) {
                    break;
                }
                ranked_chain = ranked_chain && self.policy.allows_direction(prev, to);
                let boundary = self.policy.boundary(self.root, to, ranked_chain);
                if idx + 1 < entry.path.len() {
                    if boundary.is_some() {
                        break;
                    }
                } else {
                    let rule = if entry.path.len() == 1 {
                        self.policy.direct(self.root, to)
                    } else {
                        boundary
                    };
                    if let Some(rule) = rule.filter(|&r| r == entry.rule.as_str()) {
                        valid
                            .entry((to.id.as_str(), rule))
                            .or_default()
                            .insert(entry.path.as_slice());
                    }
                }
                prev = to;
            }
        }
        valid
    }

    fn cycle_spur(
        &self,
        spur_node: &'a Package,
        forbidden_verts: &BTreeSet<&'a str>,
        forbidden_edges: &BTreeSet<&Site>,
    ) -> Option<Vec<Site>> {
        let mut seen = forbidden_verts.clone();
        seen.insert(spur_node.id.as_str());
        let mut parents: Vec<(Option<usize>, &Site)> = Vec::new();
        let mut queue: VecDeque<(&Package, usize)> = VecDeque::new();
        for &edge in self
            .graph
            .get(spur_node.name.as_str())
            .into_iter()
            .flatten()
        {
            if forbidden_edges.contains(&edge.site) {
                continue;
            }
            let Some(to) = self.rows.get(edge.site.to.as_str()) else {
                continue;
            };
            if self.root.name > to.name {
                continue;
            }
            if to.id == self.root.id {
                return Some(vec![edge.site.clone()]);
            }
            if seen.insert(to.id.as_str()) {
                let idx = parents.len();
                parents.push((None, &edge.site));
                queue.push_back((to, idx));
            }
        }
        while let Some((cur, parent_idx)) = queue.pop_front() {
            for &edge in self.graph.get(cur.name.as_str()).into_iter().flatten() {
                let Some(to) = self.rows.get(edge.site.to.as_str()) else {
                    continue;
                };
                if self.root.name > to.name {
                    continue;
                }
                if to.id == self.root.id {
                    let mut full = reconstruct_path(&parents, parent_idx);
                    full.push(edge.site.clone());
                    return Some(full);
                }
                if seen.insert(to.id.as_str()) {
                    let idx = parents.len();
                    parents.push((Some(parent_idx), &edge.site));
                    queue.push_back((to, idx));
                }
            }
        }
        None
    }

    fn shortest_new_cycle(
        &self,
        first: &Edge,
        v1: &'a Package,
        known_cycles: &BTreeSet<&[Site]>,
    ) -> Option<Vec<Site>> {
        if self.root.name > v1.name {
            return None;
        }
        if v1.id == self.root.id {
            let single = vec![first.site.clone()];
            return (!known_cycles.contains(&single.as_slice())).then_some(single);
        }
        let root_only = BTreeSet::from([self.root.id.as_str()]);
        let spur0 = self.cycle_spur(v1, &root_only, &BTreeSet::new())?;
        let mut first_cycle = Vec::with_capacity(1 + spur0.len());
        first_cycle.push(first.site.clone());
        first_cycle.extend(spur0);
        if !known_cycles.contains(&first_cycle.as_slice()) {
            return Some(first_cycle);
        }
        let mut accepted = vec![first_cycle];
        let mut candidates: BTreeSet<(usize, Vec<Site>)> = BTreeSet::new();
        while let Some(prev_path) = accepted.last() {
            for spur_idx in 1..prev_path.len() {
                let Some(root_path) = prev_path.get(..spur_idx) else {
                    continue;
                };
                let Some(last_root) = root_path.last() else {
                    continue;
                };
                let Some(spur_node) = self.rows.get(last_root.to.as_str()) else {
                    continue;
                };
                let mut forbidden_verts = BTreeSet::from([self.root.id.as_str()]);
                for site in root_path.iter().take(spur_idx.saturating_sub(1)) {
                    if let Some(pkg) = self.rows.get(site.to.as_str()) {
                        forbidden_verts.insert(pkg.id.as_str());
                    }
                }
                let forbidden_edges: BTreeSet<&Site> = accepted
                    .iter()
                    .filter(|path| path.starts_with(root_path))
                    .filter_map(|path| path.get(spur_idx))
                    .collect();
                if let Some(spur) = self.cycle_spur(spur_node, &forbidden_verts, &forbidden_edges) {
                    let mut total = Vec::with_capacity(root_path.len() + spur.len());
                    total.extend_from_slice(root_path);
                    total.extend(spur);
                    candidates.insert((total.len(), total));
                }
            }
            let (_, best) = candidates.pop_first()?;
            if !known_cycles.contains(&best.as_slice()) {
                return Some(best);
            }
            accepted.push(best);
        }
        None
    }

    fn noncycle_spur_plain(
        &self,
        spur_node: &'a Package,
        spur_ranked: bool,
        target: &'a Package,
        rule: &'static str,
        forbidden_verts: &BTreeSet<&'a str>,
        forbidden_edges: &BTreeSet<&Site>,
    ) -> Option<Vec<Site>> {
        let mut seen: BTreeSet<(&str, bool)> = BTreeSet::new();
        let mut parents: Vec<(Option<usize>, &Site)> = Vec::new();
        let mut queue: VecDeque<(&Package, bool, usize)> = VecDeque::new();
        for &edge in self
            .graph
            .get(spur_node.name.as_str())
            .into_iter()
            .flatten()
        {
            if forbidden_edges.contains(&edge.site) {
                continue;
            }
            let Some(to) = self.rows.get(edge.site.to.as_str()) else {
                continue;
            };
            if forbidden_verts.contains(to.id.as_str()) {
                continue;
            }
            let next_ranked = spur_ranked && self.policy.allows_direction(spur_node, to);
            let boundary = self.policy.boundary(self.root, to, next_ranked);
            if to.id == target.id {
                if boundary == Some(rule) {
                    return Some(vec![edge.site.clone()]);
                }
                continue;
            }
            if boundary.is_some() {
                continue;
            }
            if seen.insert((to.id.as_str(), next_ranked)) {
                let idx = parents.len();
                parents.push((None, &edge.site));
                queue.push_back((to, next_ranked, idx));
            }
        }
        while let Some((cur, cur_ranked, parent_idx)) = queue.pop_front() {
            for &edge in self.graph.get(cur.name.as_str()).into_iter().flatten() {
                let Some(to) = self.rows.get(edge.site.to.as_str()) else {
                    continue;
                };
                if forbidden_verts.contains(to.id.as_str()) {
                    continue;
                }
                let next_ranked = cur_ranked && self.policy.allows_direction(cur, to);
                let boundary = self.policy.boundary(self.root, to, next_ranked);
                if to.id == target.id {
                    if boundary == Some(rule) {
                        let mut full = reconstruct_path(&parents, parent_idx);
                        full.push(edge.site.clone());
                        return Some(full);
                    }
                    continue;
                }
                if boundary.is_some() {
                    continue;
                }
                if seen.insert((to.id.as_str(), next_ranked)) {
                    let idx = parents.len();
                    parents.push((Some(parent_idx), &edge.site));
                    queue.push_back((to, next_ranked, idx));
                }
            }
        }
        None
    }

    fn revisitable_phase1(
        &self,
        spur_node: &'a Package,
        spur_ranked: bool,
        target: &'a Package,
        rule: &'static str,
        forbidden_verts: &BTreeSet<&'a str>,
        forbidden_edges: &BTreeSet<&Site>,
    ) -> BTreeSet<&'a str> {
        if !spur_ranked {
            return BTreeSet::new();
        }
        let root_allowed_layers: BTreeSet<&str> = self
            .policy
            .directions
            .get(&self.root.layer)
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        if root_allowed_layers.is_empty() {
            return BTreeSet::new();
        }
        let mut phase1_seen: BTreeSet<&'a str> = BTreeSet::new();
        let mut phase1_allowed: Vec<&'a Package> = Vec::new();
        let mut queue: VecDeque<&'a Package> = VecDeque::new();
        for &edge in self
            .graph
            .get(spur_node.name.as_str())
            .into_iter()
            .flatten()
        {
            if forbidden_edges.contains(&edge.site) {
                continue;
            }
            let Some(to) = self.rows.get(edge.site.to.as_str()) else {
                continue;
            };
            if forbidden_verts.contains(to.id.as_str())
                || to.id == target.id
                || !self.policy.allows_direction(spur_node, to)
                || self.policy.boundary(self.root, to, true).is_some()
            {
                continue;
            }
            if phase1_seen.insert(to.id.as_str()) {
                if root_allowed_layers.contains(to.layer.as_str()) {
                    phase1_allowed.push(to);
                }
                queue.push_back(to);
            }
        }
        while let Some(cur) = queue.pop_front() {
            for &edge in self.graph.get(cur.name.as_str()).into_iter().flatten() {
                let Some(to) = self.rows.get(edge.site.to.as_str()) else {
                    continue;
                };
                if forbidden_verts.contains(to.id.as_str())
                    || to.id == target.id
                    || !self.policy.allows_direction(cur, to)
                    || self.policy.boundary(self.root, to, true).is_some()
                {
                    continue;
                }
                if phase1_seen.insert(to.id.as_str()) {
                    if root_allowed_layers.contains(to.layer.as_str()) {
                        phase1_allowed.push(to);
                    }
                    queue.push_back(to);
                }
            }
        }
        let mut revisitable: BTreeSet<&'a str> = BTreeSet::new();
        for start in phase1_allowed {
            let mut seen_return: BTreeSet<(&'a str, bool)> = BTreeSet::new();
            let mut q: VecDeque<(&'a Package, bool)> = VecDeque::from([(start, true)]);
            let mut can_revisit = false;
            while let Some((cur, cur_ranked)) = q.pop_front() {
                for &edge in self.graph.get(cur.name.as_str()).into_iter().flatten() {
                    let Some(to) = self.rows.get(edge.site.to.as_str()) else {
                        continue;
                    };
                    if forbidden_verts.contains(to.id.as_str()) || to.id == target.id {
                        continue;
                    }
                    let next_ranked = cur_ranked && self.policy.allows_direction(cur, to);
                    if self.policy.boundary(self.root, to, next_ranked).is_some() {
                        continue;
                    }
                    if to.id == start.id && !next_ranked {
                        can_revisit = true;
                        break;
                    }
                    if seen_return.insert((to.id.as_str(), next_ranked)) {
                        q.push_back((to, next_ranked));
                    }
                }
                if can_revisit {
                    break;
                }
            }
            if !can_revisit {
                continue;
            }
            let mut seen_p2: BTreeSet<&'a str> = BTreeSet::from([start.id.as_str()]);
            let mut q2: VecDeque<&'a Package> = VecDeque::from([start]);
            let mut can_reach_target = false;
            while let Some(cur) = q2.pop_front() {
                for &edge in self.graph.get(cur.name.as_str()).into_iter().flatten() {
                    let Some(to) = self.rows.get(edge.site.to.as_str()) else {
                        continue;
                    };
                    if forbidden_verts.contains(to.id.as_str()) {
                        continue;
                    }
                    let boundary = self.policy.boundary(self.root, to, false);
                    if to.id == target.id {
                        if boundary == Some(rule) {
                            can_reach_target = true;
                            break;
                        }
                        continue;
                    }
                    if boundary.is_some() {
                        continue;
                    }
                    if seen_p2.insert(to.id.as_str()) {
                        q2.push_back(to);
                    }
                }
                if can_reach_target {
                    break;
                }
            }
            if can_reach_target {
                revisitable.insert(start.id.as_str());
            }
        }
        revisitable
    }

    fn noncycle_spur_exact(
        &self,
        spur_node: &'a Package,
        spur_ranked: bool,
        target: &'a Package,
        rule: &'static str,
        forbidden_verts: &BTreeSet<&'a str>,
        forbidden_edges: &BTreeSet<&Site>,
    ) -> Option<Vec<Site>> {
        let revisitable = self.revisitable_phase1(
            spur_node,
            spur_ranked,
            target,
            rule,
            forbidden_verts,
            forbidden_edges,
        );
        let mut seen: BTreeSet<(&str, bool, BTreeSet<&str>)> = BTreeSet::new();
        let mut parents: Vec<(Option<usize>, &Site)> = Vec::new();
        let mut queue: VecDeque<(&Package, bool, usize, BTreeSet<&str>)> = VecDeque::new();
        for &edge in self
            .graph
            .get(spur_node.name.as_str())
            .into_iter()
            .flatten()
        {
            if forbidden_edges.contains(&edge.site) {
                continue;
            }
            let Some(to) = self.rows.get(edge.site.to.as_str()) else {
                continue;
            };
            if forbidden_verts.contains(to.id.as_str()) {
                continue;
            }
            let next_ranked = spur_ranked && self.policy.allows_direction(spur_node, to);
            let boundary = self.policy.boundary(self.root, to, next_ranked);
            if to.id == target.id {
                if boundary == Some(rule) {
                    return Some(vec![edge.site.clone()]);
                }
                continue;
            }
            if boundary.is_some() {
                continue;
            }
            let mut next_vis = BTreeSet::new();
            if next_ranked && revisitable.contains(to.id.as_str()) {
                next_vis.insert(to.id.as_str());
            }
            if seen.insert((to.id.as_str(), next_ranked, next_vis.clone())) {
                let idx = parents.len();
                parents.push((None, &edge.site));
                queue.push_back((to, next_ranked, idx, next_vis));
            }
        }
        while let Some((cur, cur_ranked, parent_idx, vis_allowed)) = queue.pop_front() {
            for &edge in self.graph.get(cur.name.as_str()).into_iter().flatten() {
                let Some(to) = self.rows.get(edge.site.to.as_str()) else {
                    continue;
                };
                if forbidden_verts.contains(to.id.as_str()) {
                    continue;
                }
                let next_ranked = cur_ranked && self.policy.allows_direction(cur, to);
                let boundary = self.policy.boundary(self.root, to, next_ranked);
                if to.id == target.id {
                    if boundary == Some(rule) {
                        let mut full = reconstruct_path(&parents, parent_idx);
                        full.push(edge.site.clone());
                        return Some(full);
                    }
                    continue;
                }
                if boundary.is_some() || vis_allowed.contains(to.id.as_str()) {
                    continue;
                }
                let mut next_vis = vis_allowed.clone();
                if next_ranked && revisitable.contains(to.id.as_str()) {
                    next_vis.insert(to.id.as_str());
                }
                if seen.insert((to.id.as_str(), next_ranked, next_vis.clone())) {
                    let idx = parents.len();
                    parents.push((Some(parent_idx), &edge.site));
                    queue.push_back((to, next_ranked, idx, next_vis));
                }
            }
        }
        None
    }

    fn noncycle_spur(
        &self,
        spur_node: &'a Package,
        spur_ranked: bool,
        target: &'a Package,
        rule: &'static str,
        forbidden_verts: &BTreeSet<&'a str>,
        forbidden_edges: &BTreeSet<&Site>,
    ) -> Option<Vec<Site>> {
        let fast = self.noncycle_spur_plain(
            spur_node,
            spur_ranked,
            target,
            rule,
            forbidden_verts,
            forbidden_edges,
        )?;
        if is_simple_spur(&fast) {
            return Some(fast);
        }
        self.noncycle_spur_exact(
            spur_node,
            spur_ranked,
            target,
            rule,
            forbidden_verts,
            forbidden_edges,
        )
    }

    fn shortest_new_noncycle(
        &self,
        first: &Edge,
        v1: &'a Package,
        v1_ranked: bool,
        target: &'a Package,
        rule: &'static str,
        known_paths: &BTreeSet<&[Site]>,
    ) -> Option<Vec<Site>> {
        let initial_forbidden = BTreeSet::from([self.root.id.as_str(), v1.id.as_str()]);
        let spur0 = self.noncycle_spur(
            v1,
            v1_ranked,
            target,
            rule,
            &initial_forbidden,
            &BTreeSet::new(),
        )?;
        let mut first_path = Vec::with_capacity(1 + spur0.len());
        first_path.push(first.site.clone());
        first_path.extend(spur0);
        if !known_paths.contains(&first_path.as_slice()) {
            return Some(first_path);
        }
        let mut accepted = vec![first_path];
        let mut candidates: BTreeSet<(usize, Vec<Site>)> = BTreeSet::new();
        while let Some(prev_path) = accepted.last() {
            for spur_idx in 1..prev_path.len() {
                let Some(root_path) = prev_path.get(..spur_idx) else {
                    continue;
                };
                let mut ranked_chain = true;
                let mut prev_pkg = self.root;
                let mut forbidden_verts = BTreeSet::from([self.root.id.as_str()]);
                let mut valid_prefix = true;
                for site in root_path {
                    let Some(next_pkg) = self.rows.get(site.to.as_str()) else {
                        valid_prefix = false;
                        break;
                    };
                    ranked_chain = ranked_chain && self.policy.allows_direction(prev_pkg, next_pkg);
                    forbidden_verts.insert(next_pkg.id.as_str());
                    prev_pkg = next_pkg;
                }
                if !valid_prefix {
                    continue;
                }
                let forbidden_edges: BTreeSet<&Site> = accepted
                    .iter()
                    .filter(|path| path.starts_with(root_path))
                    .filter_map(|path| path.get(spur_idx))
                    .collect();
                if let Some(spur) = self.noncycle_spur(
                    prev_pkg,
                    ranked_chain,
                    target,
                    rule,
                    &forbidden_verts,
                    &forbidden_edges,
                ) {
                    let mut total = Vec::with_capacity(root_path.len() + spur.len());
                    total.extend_from_slice(root_path);
                    total.extend(spur);
                    candidates.insert((total.len(), total));
                }
            }
            let (_, best) = candidates.pop_first()?;
            if !known_paths.contains(&best.as_slice()) {
                return Some(best);
            }
            accepted.push(best);
        }
        None
    }
}

// Traverse from each declaration separately. A known dev site cannot shadow a
// new normal site. Validate exact known baseline witnesses directly, then find
// the shortest new simple canonical cycle and shortest new simple unblocked
// witness per boundary target. Stop reporting non-cycle rules beyond the first
// forbidden boundary on a route. Keep searching for cycles even when the first
// edge itself is forbidden.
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
    let Some(v1) = rows.get(first.site.to.as_str()) else {
        return;
    };
    let search = Search {
        graph,
        rows,
        policy,
        root,
    };
    let known_valid = search.validate_known(first);
    for ((_, rule), paths) in &known_valid {
        for path in paths {
            out.extend(policy.violation(rule, path.to_vec()));
        }
    }
    let empty_known = BTreeSet::new();
    let known_cycles = known_valid
        .get(&(root.id.as_str(), "cycle"))
        .unwrap_or(&empty_known);
    if let Some(cycle) = search.shortest_new_cycle(first, v1, known_cycles) {
        out.extend(policy.violation("cycle", cycle));
    }
    if v1.id == root.id {
        return;
    }
    let v1_ranked = policy.allows_direction(root, v1);
    let first_boundary = policy.boundary(root, v1, v1_ranked);
    if let Some(rule) = policy.direct(root, v1) {
        let known_direct = known_valid
            .get(&(v1.id.as_str(), rule))
            .unwrap_or(&empty_known);
        if !known_direct.contains(&std::slice::from_ref(&first.site)) {
            out.extend(policy.violation(rule, vec![first.site.clone()]));
        }
    }
    if first_boundary.is_some() {
        return;
    }
    let mut targets: BTreeMap<&str, (&Package, &'static str, usize, &Site)> = BTreeMap::new();
    let mut seen = BTreeSet::from([(v1.id.as_str(), v1_ranked)]);
    let mut parents: Vec<(Option<usize>, &Site)> = vec![(None, &first.site)];
    let mut queue = VecDeque::from([(v1, v1_ranked, 0usize)]);
    while let Some((cur, cur_ranked, parent_idx)) = queue.pop_front() {
        for &edge in graph.get(cur.name.as_str()).into_iter().flatten() {
            let Some(to) = rows.get(edge.site.to.as_str()) else {
                continue;
            };
            if to.id == root.id || to.id == v1.id {
                continue;
            }
            let next_ranked = cur_ranked && policy.allows_direction(cur, to);
            if let Some(rule) = policy.boundary(root, to, next_ranked) {
                targets
                    .entry(to.id.as_str())
                    .or_insert((to, rule, parent_idx, &edge.site));
                continue;
            }
            if seen.insert((to.id.as_str(), next_ranked)) {
                let idx = parents.len();
                parents.push((Some(parent_idx), &edge.site));
                queue.push_back((to, next_ranked, idx));
            }
        }
    }
    for (target, rule, parent_idx, last_site) in targets.into_values() {
        let known_paths = known_valid
            .get(&(target.id.as_str(), rule))
            .unwrap_or(&empty_known);
        let mut candidate = reconstruct_path(&parents, parent_idx);
        candidate.push(last_site.clone());
        let is_simple = candidate.get(1..).is_some_and(is_simple_spur);
        if is_simple && !known_paths.contains(&candidate.as_slice()) {
            out.extend(policy.violation(rule, candidate));
        } else if let Some(path) =
            search.shortest_new_noncycle(first, v1, v1_ranked, target, rule, known_paths)
        {
            out.extend(policy.violation(rule, path));
        }
    }
}

pub fn evaluate<'a>(workspace: &'a Workspace, policy: &Policy) -> Result<Report<'a>, String> {
    let rows = policy.index(workspace)?;
    for edge in &workspace.edges {
        let site = &edge.site;
        if workspace.test_suites.contains(&site.from)
            && (site.kind != EdgeKind::Dev || site.optional)
        {
            return Err(format!("non-dev dependency in test package {}", site.from));
        }
        if edge.destination == Destination::Member && workspace.test_suites.contains(&site.to) {
            return Err(format!("dependency on test package {}", site.to));
        }
    }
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
                    && rows
                        .get(s.from.as_str())
                        .and_then(|p| policy.services.get(&p.service))
                        .is_some_and(|service| service.allowed_self_dev.contains(s));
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
