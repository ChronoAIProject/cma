use super::*;
use EdgeKind::*;
const FLORIST: &str = "florist";
const NURSERY: &str = "nursery";
const RUNTIME: &str = "runtime";
const SHARED: &str = "shared";
const INTEGRATION: &str = "integration";

fn row(name: &str, service: &str, layer: &str, allow: &[&str]) -> Package {
    Package {
        name: name.into(),
        id: name.into(),
        manifest: format!("{name}/Cargo.toml"),
        service: service.into(),
        layer: layer.into(),
        allow: allow.iter().map(|s| s.to_string()).collect(),
        leaf: false,
        deny: vec![],
        schema_gate: None,
    }
}

fn edge(from: &str, to: &str, kind: EdgeKind) -> Edge {
    Edge {
        site: Site {
            from: from.into(),
            to: to.into(),
            kind,
            manifest: format!("{from}/Cargo.toml"),
            line: 5,
            target: None,
            alias: None,
            optional: false,
            enabled_by: vec![],
            requested: vec![],
            no_default_features: false,
        },
        destination: Destination::Member,
        resolved: true,
        all_features: true,
        literal_self_dev: false,
    }
}

fn fixture(packages: Vec<Package>, edges: Vec<Edge>) -> (Workspace, Policy) {
    let ws = Workspace {
        packages: packages
            .iter()
            .map(|p| (p.name.clone(), p.manifest.clone()))
            .collect(),
        edges,
        features: BTreeMap::new(),
        test_suites: BTreeSet::new(),
    };
    let policy = Policy {
        schema_version: 1,
        packages,
        directions: BTreeMap::from([
            ("public".into(), vec!["core".into()]),
            ("core".into(), vec!["adapter".into()]),
            ("adapter".into(), vec![]),
        ]),
        isolated_services: vec![[FLORIST.into(), NURSERY.into()]],
        services: BTreeMap::from([
            (
                FLORIST.into(),
                ServicePolicy {
                    direct_edge_rule: DirectEdgeRule::HelperEdge,
                    allowed_self_dev: vec![],
                },
            ),
            (
                NURSERY.into(),
                ServicePolicy {
                    direct_edge_rule: DirectEdgeRule::GatewayTier,
                    allowed_self_dev: vec![],
                },
            ),
        ]),
        runtime_wire: vec![],
        schema_prefixes: vec!["schema".into()],
        no_io_classes: vec![],
        known: vec![],
    };
    (ws, policy)
}

fn rules(ws: &Workspace, p: &Policy) -> Result<Vec<&'static str>, String> {
    Ok(evaluate(ws, p)?.violations.iter().map(|v| v.rule).collect())
}

#[test]
fn layer_direction_applies_to_every_kind_and_same_layer() -> Result<(), String> {
    for kind in [Normal, Dev, Build] {
        for (source, dest, ok) in [
            ("public", "core", true),
            ("core", "adapter", true),
            ("public", "adapter", false),
            ("core", "public", false),
            ("adapter", "core", false),
            ("core", "core", false),
        ] {
            let (ws, p) = fixture(
                vec![
                    row("a", FLORIST, source, &["b"]),
                    row("b", FLORIST, dest, &[]),
                ],
                vec![edge("a", "b", kind)],
            );
            assert_eq!(
                rules(&ws, &p)?,
                if ok { vec![] } else { vec!["layer-direction"] }
            );
        }
    }
    Ok(())
}

#[test]
fn known_matches_the_whole_declaration_only() -> Result<(), String> {
    let mut e = edge("a", "b", Dev);
    e.site.requested = vec!["test-support".into()];
    let (mut ws, mut p) = fixture(
        vec![
            row("a", FLORIST, "public", &[]),
            row("b", FLORIST, "adapter", &[]),
        ],
        vec![e.clone()],
    );
    p.known.push(Known {
        rule: "layer-direction".into(),
        path: vec![e.site.clone()],
    });
    let r = evaluate(&ws, &p)?;
    assert!(r.summary.passes_transition && !r.summary.conforms);
    let mutations: [fn(&mut Site); 7] = [
        |s| s.line = 6,
        |s| s.kind = Normal,
        |s| s.alias = Some("new".into()),
        |s| s.target = Some("cfg(unix)".into()),
        |s| s.optional = true,
        |s| s.requested.clear(),
        |s| s.enabled_by.push("other".into()),
    ];
    for change in mutations {
        let mut new = e.clone();
        change(&mut new.site);
        ws.edges = vec![e.clone(), new];
        let r = evaluate(&ws, &p)?;
        assert_eq!((r.summary.known, r.summary.new), (1, 1));
    }
    Ok(())
}

#[test]
fn service_boundary_both_ways_and_shortest_path_through_helpers() -> Result<(), String> {
    for (a, b) in [(NURSERY, FLORIST), (FLORIST, NURSERY)] {
        let (mut ws, p) = fixture(
            vec![
                row("a", a, "bin", &["b", "via"]),
                row("b", b, "bin", &[]),
                row("via", SHARED, "utility", &["b", "long"]),
                row("long", SHARED, "utility", &["b"]),
            ],
            vec![edge("a", "via", Build), edge("via", "long", Normal)],
        );
        assert!(evaluate(&ws, &p)?.summary.conforms);
        ws.edges.extend([
            edge("via", "b", Dev),
            edge("long", "b", Normal),
            edge("a", "b", Dev),
        ]);
        let r = evaluate(&ws, &p)?;
        assert_eq!(r.violations.len(), 2);
        assert!(r.violations.iter().any(|v| v.rule == "service-isolation"
            && v.path == [edge("a", "via", Build).site, edge("via", "b", Dev).site]));
    }
    Ok(())
}

#[test]
fn runtime_only_reaches_wire_and_has_no_consumers() -> Result<(), String> {
    let (mut ws, mut p) = fixture(
        vec![
            row("r", RUNTIME, "runtime", &["wire", "peer"]),
            row("wire", SHARED, "wire", &["a"]),
            row("a", FLORIST, "core", &["r"]),
            row("peer", RUNTIME, "runtime", &[]),
        ],
        vec![edge("r", "wire", Normal)],
    );
    p.runtime_wire.push("wire".into());
    assert!(rules(&ws, &p)?.is_empty());
    ws.edges.push(edge("wire", "a", Normal));
    assert_eq!(rules(&ws, &p)?, ["runtime-isolation"]);
    for e in [
        edge("a", "r", Dev),
        edge("r", "peer", Build),
        edge("r", "a", Normal),
    ] {
        ws.edges = vec![e];
        assert_eq!(rules(&ws, &p)?, ["runtime-isolation"]);
    }
    Ok(())
}

#[test]
fn unlisted_direct_edges_use_the_service_policy_rule() -> Result<(), String> {
    for (service, rule) in [(NURSERY, "gateway-tier"), (FLORIST, "helper-edge")] {
        let (mut ws, p) = fixture(
            vec![
                row("a", service, "bin", &["b"]),
                row("b", service, "helper", &[]),
            ],
            vec![edge("a", "b", Normal)],
        );
        assert!(rules(&ws, &p)?.is_empty());
        ws.edges = vec![edge("b", "a", Dev)];
        assert_eq!(rules(&ws, &p)?, [rule]);
    }
    Ok(())
}

#[test]
fn cycle_through_dev_and_exact_self_dev_exemption() -> Result<(), String> {
    let (mut ws, mut p) = fixture(
        vec![
            row("a", NURSERY, "bin", &["b"]),
            row("b", NURSERY, "leaf", &["a"]),
        ],
        vec![edge("a", "b", Normal)],
    );
    assert!(rules(&ws, &p)?.is_empty());
    ws.edges.push(edge("b", "a", Dev));
    assert_eq!(rules(&ws, &p)?, ["cycle"]);
    let mut e = edge("b", "b", Dev);
    e.literal_self_dev = true;
    e.site.alias = Some("test-kit".into());
    ws.edges = vec![e.clone()];
    assert_eq!(rules(&ws, &p)?, ["cycle"]);
    p.services
        .get_mut(NURSERY)
        .ok_or("missing fixture service")?
        .allowed_self_dev
        .push(e.site.clone());
    let report = evaluate(&ws, &p)?;
    assert!(report.summary.conforms);
    assert_eq!(report.summary.declared.dev, 1);
    assert_eq!(report.edges, [&e]);

    let changes: [fn(&mut Edge); 9] = [
        |edge| edge.literal_self_dev = false,
        |edge| edge.site.target = Some("cfg(unix)".into()),
        |edge| edge.site.kind = Normal,
        |edge| edge.site.kind = Build,
        |edge| edge.site.alias = None,
        |edge| edge.site.alias = Some("other-kit".into()),
        |edge| edge.site.line += 1,
        |edge| edge.site.requested.push("test-support".into()),
        |edge| edge.site.no_default_features = true,
    ];
    for change in changes {
        let mut changed = e.clone();
        change(&mut changed);
        ws.edges = vec![e.clone(), changed.clone()];
        let report = evaluate(&ws, &p)?;
        assert_eq!(report.violations.len(), 1);
        assert_eq!(
            report.violations.first().map(|v| v.path.as_slice()),
            Some(&[changed.site][..])
        );
    }
    let mut other = edge("a", "a", Dev);
    other.literal_self_dev = true;
    other.site.alias = e.site.alias.clone();
    ws.edges = vec![e, other];
    assert_eq!(rules(&ws, &p)?, ["cycle"]);
    Ok(())
}

#[test]
fn malformed_self_dev_exemptions_are_rejected() -> Result<(), String> {
    let (ws, p) = fixture(
        vec![
            row("a", FLORIST, "bin", &[]),
            row("b", NURSERY, "leaf", &[]),
        ],
        vec![],
    );
    let witness = edge("b", "b", Dev).site;
    let changes: [fn(&mut Site); 7] = [
        |site| site.to = "a".into(),
        |site| site.kind = Normal,
        |site| site.target = Some("cfg(unix)".into()),
        |site| site.manifest = "wrong/Cargo.toml".into(),
        |site| site.line = 0,
        |site| site.alias = Some(String::new()),
        |site| site.optional = true,
    ];
    for (service, declarations) in [
        (FLORIST, vec![witness.clone()]),
        (NURSERY, vec![witness.clone(), witness.clone()]),
    ]
    .into_iter()
    .chain(changes.into_iter().map(|change| {
        let mut site = witness.clone();
        change(&mut site);
        (NURSERY, vec![site])
    })) {
        let mut p = p.clone();
        p.services
            .get_mut(service)
            .ok_or("missing fixture service")?
            .allowed_self_dev = declarations;
        assert!(matches!(evaluate(&ws, &p), Err(e) if e.contains("self dev-dependency exemption")));
    }
    Ok(())
}

#[test]
fn policy_must_have_unique_and_current_rows() -> Result<(), String> {
    let a = row("a", SHARED, "helper", &[]);
    let (ws, mut p) = fixture(vec![a.clone()], vec![]);
    assert!(evaluate(&ws, &p)?.summary.conforms);
    p.packages.clear();
    assert_eq!(evaluate(&ws, &p)?.missing_policy, ["a"]);
    p.packages = vec![a.clone(), a.clone()];
    assert!(evaluate(&ws, &p).is_err());
    p.packages = vec![Package {
        manifest: "old".into(),
        ..a
    }];
    assert!(evaluate(&ws, &p).is_err());
    p.schema_version = 2;
    assert!(evaluate(&ws, &p).is_err());
    Ok(())
}

#[test]
fn reserved_and_malformed_service_names_are_refused() {
    let (ws, policy) = fixture(vec![], vec![]);
    for name in [
        "shared",
        "runtime",
        "integration",
        "tool",
        "tooling",
        "Tooling",
        "tool ",
        "tool.ing",
        "2tool",
        "",
    ] {
        let mut policy = policy.clone();
        policy.services.insert(
            name.into(),
            ServicePolicy {
                direct_edge_rule: DirectEdgeRule::HelperEdge,
                allowed_self_dev: vec![],
            },
        );
        assert_eq!(
            evaluate(&ws, &policy).err(),
            Some(format!("invalid policy service name {name:?}"))
        );
    }
}

#[test]
fn tool_is_the_protected_policy_role() -> Result<(), String> {
    let (ws, mut policy) = fixture(
        vec![
            row("utility", "tool", "helper", &["service"]),
            row("service", FLORIST, "helper", &[]),
        ],
        vec![edge("utility", "service", Normal)],
    );
    policy.isolated_services = vec![["tool".into(), FLORIST.into()]];
    assert_eq!(rules(&ws, &policy)?, ["service-isolation"]);

    policy.isolated_services = vec![["tooling".into(), FLORIST.into()]];
    assert_eq!(
        evaluate(&ws, &policy).err().as_deref(),
        Some("unknown service \"tooling\" in isolated_services")
    );
    policy.isolated_services.clear();
    policy
        .packages
        .first_mut()
        .ok_or("missing utility package")?
        .service = "tooling".into();
    assert_eq!(
        evaluate(&ws, &policy).err().as_deref(),
        Some("unknown service \"tooling\" for utility")
    );
    Ok(())
}

#[test]
fn optional_features_expand_aliases_but_weak_forwarding_is_conditional() {
    let features = Features::from([
        ("gate".into(), vec!["dep:kit".into()]),
        ("default".into(), vec!["gate".into()]),
        ("weak".into(), vec!["kit?/extra".into()]),
        ("strong".into(), vec!["kit/extra".into()]),
    ]);
    assert_eq!(enablers(&features, "kit"), ["default", "gate", "strong"]);
}

#[test]
fn schema_gate_and_leaf_purity_are_root_local() -> Result<(), String> {
    let mut core = row("lib", NURSERY, "core", &[]);
    core.schema_gate = Some("api".into());
    let mut leaf = row("consumer", NURSERY, "leaf", &["lib"]);
    leaf.leaf = true;
    let mut schema = edge("lib", "schema-lib", Normal);
    schema.destination = Destination::ThirdParty;
    schema.site.optional = true;
    schema.site.enabled_by = vec!["api".into()];
    let mut dep = edge("consumer", "lib", Normal);
    let (mut ws, p) = fixture(vec![leaf, core], vec![schema.clone(), dep.clone()]);
    ws.features.insert(
        "lib".into(),
        Features::from([("api".into(), vec!["dep:schema-lib".into()])]),
    );
    assert!(rules(&ws, &p)?.is_empty());
    dep.site.requested.push("api".into());
    ws.edges = vec![schema.clone(), dep];
    assert_eq!(rules(&ws, &p)?, ["forbidden-dependency"]);
    ws.features
        .entry("lib".into())
        .or_default()
        .insert("default".into(), vec!["api".into()]);
    assert!(rules(&ws, &p)?.contains(&"schema-default"));
    schema.site.optional = false;
    ws.edges = vec![schema];
    let r = rules(&ws, &p)?;
    assert!(r.contains(&"schema-declaration") && r.contains(&"schema-gate"));
    Ok(())
}

#[test]
fn known_shortcut_cannot_hide_an_extra_dev_hop() -> Result<(), String> {
    let (mut ws, mut policy) = fixture(
        vec![
            row("a", FLORIST, "public", &["b"]),
            row("b", FLORIST, "helper", &["c"]),
            row("c", FLORIST, "adapter", &[]),
        ],
        vec![edge("a", "b", Normal), edge("b", "c", Normal)],
    );
    policy.known.push(Known {
        rule: "layer-direction".into(),
        path: ws.edges.iter().map(|e| e.site.clone()).collect(),
    });
    assert!(evaluate(&ws, &policy)?.summary.passes_transition);
    ws.edges.push(edge("b", "c", Dev));
    let r = evaluate(&ws, &policy)?;
    assert_eq!((r.summary.known, r.summary.new), (1, 1));
    assert!(r
        .violations
        .iter()
        .any(|v| !v.known && v.path.last().is_some_and(|hop| hop.kind == Dev)));
    Ok(())
}

#[test]
fn wire_transport_denial_includes_aliases_and_build_scripts() -> Result<(), String> {
    let mut wire = row("wire", SHARED, "wire", &[]);
    wire.deny.push("transport".into());
    let mut e = edge("wire", "transport", Build);
    e.destination = Destination::ThirdParty;
    e.site.alias = Some("renamed".into());
    let (mut ws, p) = fixture(vec![wire], vec![]);
    assert!(rules(&ws, &p)?.is_empty());
    ws.edges.push(e);
    assert_eq!(rules(&ws, &p)?, ["forbidden-dependency"]);
    Ok(())
}

#[test]
fn adjacent_layer_composition_obeys_the_policy_table() -> Result<(), String> {
    let cases: &[(&[&str], Option<&str>)] = &[
        (&["public", "core", "adapter"], None),
        (&["public", "core", "adapter", "leaf"], None),
        (&["public", "adapter"], Some("layer-direction")),
        (&["public", "core", "leaf"], Some("layer-direction")),
        (&["public", "helper", "adapter"], Some("layer-direction")),
        (
            &["public", "helper", "core", "adapter"],
            Some("layer-direction"),
        ),
        (
            &["public", "core", "helper", "adapter"],
            Some("layer-direction"),
        ),
        // An explicitly allowed helper between adjacent endpoints retains its
        // existing verdict. It cannot authorize a skipped endpoint further on.
        (&["public", "helper", "core"], None),
        (&["adapter", "core"], Some("layer-direction")),
        (&["core", "core"], Some("layer-direction")),
        (&["core", "helper", "core"], Some("layer-direction")),
    ];
    let names = ["a", "b", "c", "d"];
    for &(layers, expected) in cases {
        for kind in [Normal, Dev, Build] {
            let vertices: Vec<_> = names.iter().copied().zip(layers.iter().copied()).collect();
            let packages = vertices
                .iter()
                .zip(vertices.iter().skip(1).map(Some).chain([None]))
                .map(|(&(name, layer), next)| {
                    let allow: Vec<_> = next.into_iter().map(|&(name, _)| name).collect();
                    row(name, FLORIST, layer, &allow)
                })
                .collect();
            let edges = vertices
                .iter()
                .zip(vertices.iter().skip(1))
                .map(|(&(from, _), &(to, _))| edge(from, to, kind))
                .collect();
            let (ws, mut p) = fixture(packages, edges);
            p.directions.insert("adapter".into(), vec!["leaf".into()]);
            p.directions.insert("leaf".into(), vec![]);
            let report = evaluate(&ws, &p)?;
            let from_a: Vec<_> = report
                .violations
                .iter()
                .filter(|v| v.from == "a")
                .map(|v| v.rule)
                .collect();
            assert_eq!(from_a, expected.as_slice(), "{layers:?} {kind:?}");
        }
    }
    Ok(())
}

#[test]
fn ranked_paths_do_not_hide_isolation_or_cycles() -> Result<(), String> {
    let (mut ws, p) = fixture(
        vec![
            row("a", FLORIST, "public", &[]),
            row("b", FLORIST, "core", &[]),
            row("c", FLORIST, "adapter", &["h", "a", "r"]),
            row("h", SHARED, "helper", &["g"]),
            row("g", NURSERY, "helper", &[]),
            row("r", RUNTIME, "runtime", &[]),
        ],
        vec![
            edge("a", "b", Normal),
            edge("b", "c", Build),
            edge("c", "h", Normal),
            edge("h", "g", Build),
            edge("c", "r", Dev),
            edge("c", "a", Dev),
        ],
    );
    for (rule, path) in [
        ("service-isolation", &["a", "b", "c", "h", "g"][..]),
        ("runtime-isolation", &["a", "b", "c", "r"][..]),
        ("cycle", &["a", "b", "c", "a"][..]),
        ("layer-direction", &["c", "a"][..]),
    ] {
        let report = evaluate(&ws, &p)?;
        assert!(
            report.violations.iter().any(|v| {
                v.rule == rule
                    && Some(v.from.as_str()) == path.first().copied()
                    && v.path
                        .iter()
                        .map(|s| s.to.as_str())
                        .eq(path.iter().copied().skip(1))
            }),
            "{rule}: {path:?}"
        );
    }

    // A listed successor still fails the higher-priority isolation check.
    ws.edges = vec![edge("a", "b", Normal), edge("b", "c", Normal)];
    for (service, rule) in [
        (NURSERY, "service-isolation"),
        (RUNTIME, "runtime-isolation"),
    ] {
        let mut p = p.clone();
        if let Some(adapter) = p.packages.iter_mut().find(|p| p.name == "c") {
            adapter.service = service.into();
        }
        let r = evaluate(&ws, &p)?;
        assert_eq!(r.violations.len(), 2);
        assert!(r.violations.iter().any(|v| v.from == "a" && v.rule == rule));
        assert!(r.violations.iter().any(|v| v.from == "b" && v.rule == rule));
    }
    Ok(())
}

#[test]
fn cyclic_layer_order_is_invalid_but_a_diamond_is_valid() {
    let (ws, mut p) = fixture(vec![], vec![]);
    p.directions
        .insert("public".into(), vec!["core".into(), "other".into()]);
    p.directions.insert("other".into(), vec!["adapter".into()]);
    assert!(evaluate(&ws, &p).is_ok());
    for cycle in ["public", "adapter"] {
        p.directions.insert("adapter".into(), vec![cycle.into()]);
        assert!(matches!(evaluate(&ws, &p), Err(e) if e == "cyclic layer in directions"));
    }
}

// Enumerate declaration paths on small acyclic graphs. The expected verdict is
// a literal list of minimal forbidden vertex sequences for this fixed policy.
// This oracle has no traversal state to merge and does not call policy helpers.
#[test]
fn exhaustive_layer_oracle_keeps_parallel_helper_paths_visible() -> Result<(), String> {
    let candidates = [
        ("a", "b"),
        ("a", "h"),
        ("a", "c"),
        ("a", "x"),
        ("b", "h"),
        ("b", "c"),
        ("b", "x"),
        ("h", "c"),
        ("h", "x"),
        ("c", "x"),
    ];
    // a: public, b: core, h: helper, c and x: adapter. The entries
    // ending in c and x include the distinct direct and transitive routes.
    let forbidden: &[&[&str]] = &[
        &["a", "c"],
        &["a", "x"],
        &["a", "h", "c"],
        &["a", "h", "x"],
        &["a", "b", "h", "c"],
        &["a", "b", "h", "x"],
        &["a", "b", "c", "x"],
        &["c", "x"],
    ];
    let packages = vec![
        row("a", FLORIST, "public", &["h"]),
        row("b", FLORIST, "core", &["h"]),
        row("h", SHARED, "helper", &["c", "x"]),
        row("c", FLORIST, "adapter", &[]),
        row("x", FLORIST, "adapter", &[]),
    ];
    for mask in 0..(1 << candidates.len()) {
        let present: BTreeSet<(&str, &str)> = candidates
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(i, pair)| (mask & (1 << i) != 0).then_some(pair))
            .collect();
        let edges = present
            .iter()
            .map(|&(from, to)| edge(from, to, Normal))
            .collect();
        let (ws, p) = fixture(packages.clone(), edges);
        let mut minimum: BTreeMap<_, &[&str]> = BTreeMap::new();
        for route in forbidden.iter().copied() {
            if route
                .iter()
                .copied()
                .zip(route.iter().copied().skip(1))
                .all(|hop| present.contains(&hop))
            {
                let key = (route.first(), route.get(1), route.last());
                let best = minimum.entry(key).or_insert(route);
                *best = (*best).min(route);
            }
        }
        let expected: BTreeSet<_> = minimum.values().map(|route| route.join(" ")).collect();
        let report = evaluate(&ws, &p)?;
        let mut actual = BTreeSet::new();
        for v in &report.violations {
            assert_eq!(v.rule, "layer-direction");
            actual.insert(
                std::iter::once(v.from.as_str())
                    .chain(v.path.iter().map(|s| s.to.as_str()))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        assert_eq!(actual, expected, "{present:?}");
        assert_eq!(report.violations.len(), expected.len());
    }
    Ok(())
}

#[test]
fn isolation_witness_is_shortest_across_ranked_and_helper_paths() -> Result<(), String> {
    for (service, rule) in [
        (NURSERY, "service-isolation"),
        (RUNTIME, "runtime-isolation"),
    ] {
        let entry = edge("a", "b", Dev);
        let mut adjacent = edge("b", "c", Build);
        adjacent.site.alias = Some("ranked".into());
        let detour = edge("b", "h", Build);
        let mut exit = edge("h", "c", Dev);
        exit.site.alias = Some("via-helper".into());
        let (ws, mut p) = fixture(
            vec![
                row("a", FLORIST, "public", &[]),
                row("b", FLORIST, "core", &["h"]),
                row("c", service, "adapter", &[]),
                row("h", FLORIST, "helper", &["c"]),
            ],
            vec![
                entry.clone(),
                adjacent.clone(),
                detour.clone(),
                exit.clone(),
            ],
        );
        let shortest = vec![entry.site.clone(), adjacent.site];
        let longer = vec![entry.site, detour.site, exit.site];
        let witnesses = |p: &Policy| {
            Ok::<_, String>(
                evaluate(&ws, p)?
                    .violations
                    .into_iter()
                    .filter(|v| v.from == "a" && v.to == "c")
                    .map(|v| (v.rule, v.known, v.path))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(witnesses(&p)?, [(rule, false, shortest.clone())]);
        p.known.push(Known {
            rule: rule.into(),
            path: shortest.clone(),
        });
        assert_eq!(
            witnesses(&p)?,
            [(rule, true, shortest.clone()), (rule, false, longer)]
        );
        let known_site = p
            .known
            .last_mut()
            .and_then(|entry| entry.path.last_mut())
            .ok_or("missing known endpoint")?;
        known_site.alias = Some("previous-alias".into());
        assert_eq!(witnesses(&p)?, [(rule, false, shortest)]);
    }
    Ok(())
}

#[test]
fn smaller_name_cannot_hide_a_cycle_after_a_merge() -> Result<(), String> {
    let (ws, p) = fixture(
        vec![
            row("a", FLORIST, "helper", &["d"]),
            row("b", FLORIST, "helper", &["c"]),
            row("c", FLORIST, "helper", &["a", "e"]),
            row("d", FLORIST, "helper", &["b"]),
            row("e", FLORIST, "helper", &["d"]),
        ],
        vec![
            edge("b", "c", Normal),
            edge("c", "a", Dev),
            edge("a", "d", Normal),
            edge("c", "e", Normal),
            edge("e", "d", Normal),
            edge("d", "b", Dev),
        ],
    );
    let report = evaluate(&ws, &p)?;
    assert_eq!(report.violations.len(), 2);
    assert!(report.violations.iter().all(|v| v.rule == "cycle"));
    assert!(report.violations.iter().any(|v| v.path
        == [
            edge("b", "c", Normal).site,
            edge("c", "e", Normal).site,
            edge("e", "d", Normal).site,
            edge("d", "b", Dev).site,
        ]));
    Ok(())
}

#[test]
fn shortest_cycle_keeps_a_new_detour_distinct_from_a_known_return() -> Result<(), String> {
    let (ws, mut p) = fixture(
        vec![
            row("a", FLORIST, "public", &[]),
            row("b", FLORIST, "core", &["h"]),
            row("c", FLORIST, "adapter", &[]),
            row("h", FLORIST, "helper", &["c"]),
        ],
        vec![
            edge("a", "b", Normal),
            edge("b", "c", Build),
            edge("b", "h", Normal),
            edge("h", "c", Normal),
            edge("c", "a", Dev),
        ],
    );
    let cycles = |policy: &Policy| {
        Ok::<_, String>(
            evaluate(&ws, policy)?
                .violations
                .into_iter()
                .filter(|v| v.rule == "cycle")
                .map(|v| (v.known, v.path))
                .collect::<Vec<_>>(),
        )
    };
    let short = vec![
        edge("a", "b", Normal).site,
        edge("b", "c", Build).site,
        edge("c", "a", Dev).site,
    ];
    let long = vec![
        edge("a", "b", Normal).site,
        edge("b", "h", Normal).site,
        edge("h", "c", Normal).site,
        edge("c", "a", Dev).site,
    ];
    assert_eq!(cycles(&p)?, [(false, short.clone())]);
    p.known.push(Known {
        rule: "cycle".into(),
        path: short.clone(),
    });
    assert_eq!(cycles(&p)?, [(true, short), (false, long)]);
    Ok(())
}

#[test]
fn known_cycle_or_wrong_rule_prefix_does_not_duplicate_new_isolation_witness() -> Result<(), String>
{
    let e_ab = edge("a", "b", Normal);
    let e_bc = edge("b", "c", Build);
    let e_bh = edge("b", "h", Normal);
    let e_hc = edge("h", "c", Dev);
    let e_ca = edge("c", "a", Dev);
    let (ws, mut p) = fixture(
        vec![
            row("a", FLORIST, "public", &[]),
            row("b", FLORIST, "core", &["h"]),
            row("c", NURSERY, "adapter", &["a"]),
            row("h", FLORIST, "helper", &["c"]),
        ],
        vec![e_ab.clone(), e_bc.clone(), e_bh, e_hc, e_ca.clone()],
    );
    let short_iso = vec![e_ab.site.clone(), e_bc.site.clone()];
    let iso = |policy: &Policy| {
        Ok::<_, String>(
            evaluate(&ws, policy)?
                .violations
                .into_iter()
                .filter(|v| v.from == "a" && v.to == "c" && v.rule == "service-isolation")
                .map(|v| (v.known, v.path))
                .collect::<Vec<_>>(),
        )
    };
    p.known.push(Known {
        rule: "cycle".into(),
        path: vec![e_ab.site, e_bc.site, e_ca.site],
    });
    assert_eq!(iso(&p)?, [(false, short_iso.clone())]);

    p.known = vec![Known {
        rule: "layer-direction".into(),
        path: short_iso.clone(),
    }];
    assert_eq!(iso(&p)?, [(false, short_iso)]);
    Ok(())
}

#[test]
fn reverse_layer_edge_does_not_fabricate_non_simple_layer_violation() -> Result<(), String> {
    let e_ab = edge("a", "b", Normal);
    let e_bc = edge("b", "c", Normal);
    let e_cb = edge("c", "b", Dev);
    let (ws, mut p) = fixture(
        vec![
            row("a", FLORIST, "public", &[]),
            row("b", FLORIST, "core", &[]),
            row("c", FLORIST, "adapter", &[]),
        ],
        vec![e_ab, e_bc.clone(), e_cb.clone()],
    );
    let report = evaluate(&ws, &p)?;
    assert!(!report.violations.iter().any(|v| v.from == "a"));
    assert_eq!(report.violations.len(), 2);

    p.known.push(Known {
        rule: "cycle".into(),
        path: vec![e_bc.site, e_cb.site.clone()],
    });
    p.known.push(Known {
        rule: "layer-direction".into(),
        path: vec![e_cb.site],
    });
    let baselined = evaluate(&ws, &p)?;
    assert!(baselined.summary.passes_transition);
    assert_eq!((baselined.summary.known, baselined.summary.new), (2, 0));
    Ok(())
}

#[test]
fn known_cycles_do_not_fabricate_figure_eight_or_hide_longer_simple_cycle() -> Result<(), String> {
    let e_ab = edge("a", "b", Normal);
    let e_bc = edge("b", "c", Normal);
    let e_ca = edge("c", "a", Dev);
    let e_cb = edge("c", "b", Dev);
    let e_bg = edge("b", "g", Normal);
    let (mut ws, mut p) = fixture(
        vec![
            row("a", FLORIST, "helper", &["b"]),
            row("b", SHARED, "helper", &["c", "d", "g"]),
            row("c", SHARED, "helper", &["a", "b"]),
            row("d", SHARED, "helper", &["e"]),
            row("e", SHARED, "helper", &["f"]),
            row("f", SHARED, "helper", &["h"]),
            row("g", NURSERY, "helper", &[]),
            row("h", SHARED, "helper", &["a"]),
        ],
        vec![
            e_ab.clone(),
            e_bc.clone(),
            e_ca.clone(),
            e_cb.clone(),
            e_bg.clone(),
        ],
    );
    p.known.extend([
        Known {
            rule: "cycle".into(),
            path: vec![e_ab.site.clone(), e_bc.site.clone(), e_ca.site],
        },
        Known {
            rule: "cycle".into(),
            path: vec![e_bc.site, e_cb.site],
        },
        Known {
            rule: "service-isolation".into(),
            path: vec![e_ab.site.clone(), e_bg.site],
        },
    ]);
    let clean = evaluate(&ws, &p)?;
    assert!(clean.summary.passes_transition);
    assert_eq!((clean.summary.known, clean.summary.new), (3, 0));

    let e_bd = edge("b", "d", Normal);
    let e_de = edge("d", "e", Normal);
    let e_ef = edge("e", "f", Normal);
    let e_fh = edge("f", "h", Normal);
    let e_ha = edge("h", "a", Dev);
    ws.edges.extend([
        e_bd.clone(),
        e_de.clone(),
        e_ef.clone(),
        e_fh.clone(),
        e_ha.clone(),
    ]);
    let with_longer = evaluate(&ws, &p)?;
    let new_cycles: Vec<_> = with_longer
        .violations
        .iter()
        .filter(|v| v.rule == "cycle" && !v.known)
        .map(|v| &v.path)
        .collect();
    assert_eq!(
        new_cycles,
        [&vec![
            e_ab.site, e_bd.site, e_de.site, e_ef.site, e_fh.site, e_ha.site,
        ]]
    );
    Ok(())
}

#[test]
fn simple_path_search_keeps_alternate_simple_cycle_and_layer_route_visible() -> Result<(), String> {
    let e_au = edge("a", "u", Normal);
    let e_ub = edge("u", "b", Normal);
    let e_ba = edge("b", "a", Dev);
    let e_bh = edge("b", "h", Normal);
    let e_ux = edge("u", "x", Normal);
    let e_xh = edge("x", "h", Normal);
    let e_hb = edge("h", "b", Normal);

    let (ws_cyc, mut p_cyc) = fixture(
        vec![
            row("a", FLORIST, "helper", &["u"]),
            row("b", FLORIST, "helper", &["a", "h"]),
            row("h", FLORIST, "helper", &["b"]),
            row("u", FLORIST, "helper", &["b", "x"]),
            row("x", FLORIST, "helper", &["h"]),
        ],
        vec![
            e_au.clone(),
            e_ub.clone(),
            e_ba.clone(),
            e_bh.clone(),
            e_ux.clone(),
            e_xh.clone(),
            e_hb.clone(),
        ],
    );
    p_cyc.known.push(Known {
        rule: "cycle".into(),
        path: vec![e_au.site.clone(), e_ub.site.clone(), e_ba.site.clone()],
    });
    let new_cycles: Vec<_> = evaluate(&ws_cyc, &p_cyc)?
        .violations
        .into_iter()
        .filter(|v| v.from == "a" && v.rule == "cycle" && !v.known)
        .map(|v| v.path)
        .collect();
    assert_eq!(
        new_cycles,
        [vec![
            e_au.site.clone(),
            e_ux.site.clone(),
            e_xh.site.clone(),
            e_hb.site.clone(),
            e_ba.site,
        ]]
    );

    let (ws_layer, p_layer) = fixture(
        vec![
            row("a", FLORIST, "public", &[]),
            row("u", FLORIST, "core", &["x"]),
            row("b", FLORIST, "adapter", &["h"]),
            row("h", FLORIST, "helper", &["b"]),
            row("x", FLORIST, "helper", &["h"]),
        ],
        vec![
            e_au.clone(),
            e_ub,
            e_bh,
            e_ux.clone(),
            e_xh.clone(),
            e_hb.clone(),
        ],
    );
    let layer_from_a: Vec<_> = evaluate(&ws_layer, &p_layer)?
        .violations
        .into_iter()
        .filter(|v| v.from == "a" && v.rule == "layer-direction")
        .map(|v| v.path)
        .collect();
    assert_eq!(
        layer_from_a,
        [vec![e_au.site, e_ux.site, e_xh.site, e_hb.site]]
    );
    Ok(())
}

#[test]
fn cyclic_transitive_directions_keeps_simple_detour_visible_over_loop() -> Result<(), String> {
    let e_au = edge("a", "u", Normal);
    let e_um = edge("u", "m", Normal);
    let e_mh = edge("m", "h", Normal);
    let e_hm = edge("h", "m", Normal);
    let e_mt = edge("m", "t", Normal);
    let e_ux1 = edge("u", "x1", Normal);
    let e_x1x2 = edge("x1", "x2", Normal);
    let e_x2h = edge("x2", "h", Normal);
    let e_x2y = edge("x2", "y", Normal);
    let e_yh = edge("y", "h", Normal);
    let (ws, mut p) = fixture(
        vec![
            row("a", FLORIST, "l0", &[]),
            row("u", FLORIST, "l1", &["x1"]),
            row("m", FLORIST, "l2", &["h"]),
            row("t", FLORIST, "l3", &[]),
            row("h", FLORIST, "helper", &["m"]),
            row("x1", FLORIST, "helper", &["x2"]),
            row("x2", FLORIST, "helper", &["h", "y"]),
            row("y", FLORIST, "helper", &["h"]),
        ],
        vec![
            e_au.clone(),
            e_um,
            e_mh,
            e_hm.clone(),
            e_mt.clone(),
            e_ux1.clone(),
            e_x1x2.clone(),
            e_x2h.clone(),
            e_x2y.clone(),
            e_yh.clone(),
        ],
    );
    p.directions = BTreeMap::from([
        ("l0".into(), vec!["l1".into(), "l2".into()]),
        ("l1".into(), vec!["l2".into()]),
        ("l2".into(), vec!["l3".into()]),
        ("l3".into(), vec![]),
    ]);
    let layer_to_t = |policy: &Policy| {
        Ok::<_, String>(
            evaluate(&ws, policy)?
                .violations
                .into_iter()
                .filter(|v| v.from == "a" && v.to == "t" && v.rule == "layer-direction")
                .map(|v| (v.known, v.path))
                .collect::<Vec<_>>(),
        )
    };
    let short_simple = vec![
        e_au.site.clone(),
        e_ux1.site.clone(),
        e_x1x2.site.clone(),
        e_x2h.site,
        e_hm.site.clone(),
        e_mt.site.clone(),
    ];
    let long_simple = vec![
        e_au.site,
        e_ux1.site,
        e_x1x2.site,
        e_x2y.site,
        e_yh.site,
        e_hm.site,
        e_mt.site,
    ];
    assert_eq!(layer_to_t(&p)?, [(false, short_simple.clone())]);

    p.known.push(Known {
        rule: "layer-direction".into(),
        path: short_simple.clone(),
    });
    assert_eq!(
        layer_to_t(&p)?,
        [(true, short_simple), (false, long_simple)]
    );
    Ok(())
}

#[test]
fn transitive_directions_dag_avoids_subset_blowup_on_acyclic_and_tail_cycle() -> Result<(), String>
{
    let k = 18usize;
    let mut dirs = BTreeMap::new();
    dirs.insert("l0".into(), (1..=k).map(|i| format!("l{i}")).collect());
    for i in 1..=k {
        let mut succ = Vec::new();
        if i < k {
            succ.push(format!("l{}", i + 1));
        }
        if i + 2 <= k {
            succ.push(format!("l{}", i + 2));
        }
        if i == k {
            succ.push("l_end".into());
        }
        dirs.insert(format!("l{i}"), succ);
    }
    dirs.insert("l_end".into(), vec![]);

    let mut pkgs = vec![row("root", FLORIST, "l0", &[])];
    for i in 1..=k {
        pkgs.push(row(
            &format!("v{i:02}"),
            FLORIST,
            &format!("l{i}"),
            &["h00", "x00"],
        ));
    }
    for j in 0..k {
        let next = if j + 1 < k {
            format!("h{:02}", j + 1)
        } else {
            "tgt".into()
        };
        pkgs.push(row(&format!("h{j:02}"), FLORIST, "helper", &[&next, "v18"]));
    }
    let detour_len = 14usize;
    for j in 0..detour_len {
        let next = if j + 1 < detour_len {
            format!("x{:02}", j + 1)
        } else {
            "h00".into()
        };
        pkgs.push(row(&format!("x{j:02}"), FLORIST, "helper", &[&next]));
    }
    pkgs.push(row("tgt", FLORIST, "l_end", &[]));

    let mut edges = vec![edge("root", "v01", Normal)];
    for i in 1..=k {
        if i < k {
            edges.push(edge(&format!("v{i:02}"), &format!("v{:02}", i + 1), Normal));
        }
        if i + 2 <= k {
            edges.push(edge(&format!("v{i:02}"), &format!("v{:02}", i + 2), Normal));
        }
    }
    edges.push(edge("v18", "h00", Normal));
    for j in 0..(k - 1) {
        edges.push(edge(&format!("h{j:02}"), &format!("h{:02}", j + 1), Normal));
    }
    edges.push(edge(&format!("h{:02}", k - 1), "tgt", Normal));

    let (mut ws, mut p) = fixture(pkgs, edges);
    p.directions = dirs;

    // Part 1: Acyclic Fibonacci transitive DAG.
    let acyclic = evaluate(&ws, &p)?;
    let from_root: Vec<_> = acyclic
        .violations
        .iter()
        .filter(|v| v.from == "root" && v.to == "tgt" && v.rule == "layer-direction")
        .collect();
    assert_eq!(from_root.len(), 1);
    assert_eq!(from_root.first().map(|v| v.path.len()), Some(1 + 9 + 1 + k));

    // Part 2: Add a tail cycle on v18 (root -> v01 -> ... -> v18 -> h00 -> v18 -> tgt,
    // length 13, non-simple) plus a longer simple detour (length 18) so the plain BFS
    // finds the non-simple shortcut and invokes exact fallback with revisitable = {v18}.
    ws.edges.retain(|e| e.site.to != "tgt");
    ws.edges.extend([
        edge("v18", "tgt", Normal),
        edge("h00", "v18", Normal),
        edge("v01", "x00", Normal),
    ]);
    for j in 0..(detour_len - 1) {
        ws.edges
            .push(edge(&format!("x{j:02}"), &format!("x{:02}", j + 1), Normal));
    }
    ws.edges
        .push(edge(&format!("x{:02}", detour_len - 1), "h00", Normal));
    let cyclic = evaluate(&ws, &p)?;
    let cyclic_from_root: Vec<_> = cyclic
        .violations
        .iter()
        .filter(|v| v.from == "root" && v.to == "tgt" && v.rule == "layer-direction")
        .collect();
    assert_eq!(cyclic_from_root.len(), 1);
    assert_eq!(
        cyclic_from_root.first().map(|v| v.path.len()),
        Some(1 + 1 + detour_len + 2)
    );
    Ok(())
}

#[test]
fn integration_roots_have_only_reviewed_dev_edges() -> Result<(), String> {
    let (mut ws, mut policy) = fixture(
        vec![
            row("suite", INTEGRATION, "integration", &["one", "two"]),
            row("one", FLORIST, "binary", &[]),
            row("two", NURSERY, "binary", &[]),
        ],
        vec![edge("suite", "one", Dev), edge("suite", "two", Dev)],
    );
    assert!(evaluate(&ws, &policy).is_err());
    ws.test_suites.insert("suite".into());
    assert!(rules(&ws, &policy)?.is_empty());
    for kind in [Normal, Build] {
        ws.edges.push(edge("suite", "one", kind));
        assert!(evaluate(&ws, &policy).is_err());
        ws.edges.pop();
    }
    for kind in [Normal, Build, Dev] {
        ws.edges.push(edge("one", "suite", kind));
        assert!(evaluate(&ws, &policy).is_err());
        ws.edges.pop();
        ws.edges.push(edge("one", "two", kind));
        assert!(rules(&ws, &policy)?.contains(&"service-isolation"));
        ws.edges.pop();
    }
    let suite = policy.packages.first_mut().ok_or("missing suite")?;
    suite.allow.pop();
    assert_eq!(rules(&ws, &policy)?, ["helper-edge"]);
    Ok(())
}

#[test]
fn integration_policy_forbids_blanket_grants_and_preserves_runtime_isolation() -> Result<(), String>
{
    // 1. "integration" cannot appear in directions (no blanket layer grants).
    let (mut ws, mut policy) = fixture(
        vec![
            row("suite", INTEGRATION, "integration", &[]),
            row("one", FLORIST, "public", &[]),
        ],
        vec![edge("suite", "one", Dev)],
    );
    ws.test_suites.insert("suite".into());
    policy
        .directions
        .insert("integration".into(), vec!["public".into()]);
    assert!(evaluate(&ws, &policy).is_err());

    // 2. Test suite IDs cannot appear in any allow list or runtime_wire.
    let (mut ws2, mut policy2) = fixture(
        vec![
            row("suite", INTEGRATION, "integration", &[]),
            row("one", FLORIST, "binary", &["suite"]),
        ],
        vec![],
    );
    ws2.test_suites.insert("suite".into());
    assert!(evaluate(&ws2, &policy2).is_err());
    for pkg in &mut policy2.packages {
        pkg.allow.clear();
    }
    policy2.runtime_wire.push("suite".into());
    assert!(evaluate(&ws2, &policy2).is_err());

    // 3. Unknown test_suites entry outside workspace.packages is rejected.
    let (mut ws3, policy3) = fixture(vec![row("one", FLORIST, "binary", &[])], vec![]);
    ws3.test_suites.insert("phantom".into());
    assert!(evaluate(&ws3, &policy3).is_err());

    // 4. RUNTIME isolation holds directly, transitively, and in Policy::index.
    let (mut ws4, mut policy4) = fixture(
        vec![
            row("suite", INTEGRATION, "integration", &["one"]),
            row("one", FLORIST, "binary", &[]),
            row("rt", RUNTIME, "layer4", &[]),
        ],
        vec![edge("suite", "rt", Dev)],
    );
    ws4.test_suites.insert("suite".into());
    assert_eq!(rules(&ws4, &policy4)?, ["runtime-isolation"]);

    ws4.edges = vec![edge("suite", "one", Dev), edge("one", "rt", Normal)];
    let rt_report = evaluate(&ws4, &policy4)?;
    assert!(rt_report
        .violations
        .iter()
        .any(|v| v.from == "suite" && v.to == "rt" && v.rule == "runtime-isolation"));
    assert!(rt_report
        .violations
        .iter()
        .any(|v| v.from == "one" && v.to == "rt" && v.rule == "runtime-isolation"));

    let suite_row = policy4.packages.first_mut().ok_or("missing suite")?;
    suite_row.allow.push("rt".into());
    assert!(evaluate(&ws4, &policy4).is_err());

    // 5. Third-party normal/build deps, optional dev deps, and self-dev on suite are rejected.
    let (mut ws5, policy5) = fixture(
        vec![
            row("suite", INTEGRATION, "integration", &["one"]),
            row("one", FLORIST, "binary", &[]),
        ],
        vec![],
    );
    ws5.test_suites.insert("suite".into());
    for kind in [Normal, Build] {
        let mut tp = edge("suite", "serde", kind);
        tp.destination = Destination::ThirdParty;
        ws5.edges.push(tp);
        assert!(evaluate(&ws5, &policy5).is_err());
        ws5.edges.pop();
    }
    let mut tp_dev = edge("suite", "serde", Dev);
    tp_dev.destination = Destination::ThirdParty;
    ws5.edges.push(tp_dev);
    assert!(rules(&ws5, &policy5)?.is_empty());

    let mut opt_dev = edge("suite", "one", Dev);
    opt_dev.site.optional = true;
    ws5.edges.push(opt_dev);
    assert!(evaluate(&ws5, &policy5).is_err());
    ws5.edges.pop();

    let mut self_dev = edge("suite", "suite", Dev);
    self_dev.literal_self_dev = true;
    ws5.edges.push(self_dev);
    assert!(evaluate(&ws5, &policy5).is_err());
    Ok(())
}
