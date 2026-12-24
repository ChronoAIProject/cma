//! Cargo exposes implicit features in package.features. Expand only local
//! aliases here. A weak forward requests a child feature but cannot enable it.
use super::*;

pub type Features = BTreeMap<String, Vec<String>>;

fn expand(features: &Features, seeds: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    let mut pending: Vec<_> = seeds.into_iter().collect();
    let mut result = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if result.insert(name.clone()) {
            pending.extend(features.get(&name).into_iter().flatten().cloned());
        }
    }
    result
}

pub fn enablers(features: &Features, alias: &str) -> Vec<String> {
    features
        .keys()
        .filter(|name| {
            expand(features, [(*name).clone()]).iter().any(|token| {
                token.strip_prefix("dep:") == Some(alias)
                    || token.split_once('/').is_some_and(|(key, _)| key == alias)
            })
        })
        .cloned()
        .collect()
}

// Recompute local feature unification per audit root, so schema requests from
// the service binary cannot leak into an unrelated leaf or default core build.
fn closure<'a>(
    workspace: &'a Workspace,
    root: &Package,
    seeds: Vec<String>,
    force: bool,
) -> Vec<&'a Edge> {
    let mut active = BTreeSet::new();
    let mut requests = BTreeMap::from([(
        root.name.clone(),
        seeds.into_iter().collect::<BTreeSet<_>>(),
    )]);
    let mut queue = VecDeque::from([root.name.clone()]);
    let empty = Features::new();
    while let Some(name) = queue.pop_front() {
        let Some(selected) = requests.get(&name) else {
            continue;
        };
        let tokens = expand(
            workspace.features.get(&name).unwrap_or(&empty),
            selected.iter().cloned(),
        );
        for e in workspace.edges.iter().filter(|e| e.site.from == name) {
            let s = &e.site;
            if s.optional
                && !(force && name == root.name)
                && !s.enabled_by.iter().any(|f| tokens.contains(f))
            {
                continue;
            }
            active.insert(e);
            if e.destination != Destination::Member {
                continue;
            }
            let key = s.alias.as_ref().unwrap_or(&s.to);
            let first = !requests.contains_key(&s.to);
            let child = requests.entry(s.to.clone()).or_default();
            let before = child.len();
            if !s.no_default_features {
                child.insert("default".into());
            }
            child.extend(s.requested.iter().cloned());
            for t in &tokens {
                if let Some((alias, feature)) = t.split_once('/') {
                    if alias.trim_end_matches('?') == key {
                        child.insert(feature.into());
                    }
                }
            }
            if first || child.len() != before {
                queue.push_back(s.to.clone());
            }
        }
    }
    active.into_iter().collect()
}

fn forbidden(
    root: &Package,
    edges: &[&Edge],
    predicate: impl Fn(&Site) -> bool,
    rule: &'static str,
    policy: &Policy,
    out: &mut Vec<Violation>,
) {
    let mut queue = VecDeque::from([(root.name.as_str(), Vec::new())]);
    let mut seen = BTreeSet::from([root.name.as_str()]);
    while let Some((parent, path)) = queue.pop_front() {
        for edge in edges.iter().filter(|edge| edge.site.from == parent) {
            let mut next = path.clone();
            next.push(edge.site.clone());
            if predicate(&edge.site) {
                out.extend(policy.violation(rule, next));
            } else if edge.destination == Destination::Member && seen.insert(&edge.site.to) {
                queue.push_back((&edge.site.to, next));
            }
        }
    }
}

pub(super) fn check(workspace: &Workspace, policy: &Policy, out: &mut Vec<Violation>) {
    let schema = |site: &Site| {
        policy
            .schema_prefixes
            .iter()
            .any(|p| site.to.starts_with(p))
    };
    for row in &policy.packages {
        if !row.leaf && row.deny.is_empty() && row.schema_gate.is_none() {
            continue;
        }
        let empty = Features::new();
        let features = workspace.features.get(&row.name).unwrap_or(&empty);
        let all = closure(workspace, row, features.keys().cloned().collect(), true);
        forbidden(
            row,
            &all,
            |s| row.deny.contains(&s.to) || (row.leaf && schema(s)),
            "forbidden-dependency",
            policy,
            out,
        );

        let Some(gate) = &row.schema_gate else {
            continue;
        };
        let gated = closure(workspace, row, vec![gate.clone()], false);
        for edge in all
            .iter()
            .filter(|e| e.site.from == row.name && schema(&e.site))
        {
            if !edge.site.optional || edge.site.kind != EdgeKind::Normal || !gated.contains(edge) {
                out.extend(policy.violation("schema-declaration", vec![edge.site.clone()]));
            }
        }
        // Union of every entry point which does not imply the gate. This
        // covers combinations of activation and weak forwarding.
        let nongated = features
            .keys()
            .filter(|f| !expand(features, [(*f).clone()]).contains(gate))
            .cloned()
            .collect();
        let default = closure(workspace, row, vec!["default".into()], false);
        let bypass = closure(workspace, row, nongated, false);
        forbidden(row, &default, schema, "schema-default", policy, out);
        forbidden(row, &bypass, schema, "schema-gate", policy, out);
    }
}
