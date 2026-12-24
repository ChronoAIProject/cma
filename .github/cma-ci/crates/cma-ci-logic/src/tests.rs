use super::*;
use EdgeKind::*;
use Service::*;

fn row(name: &str, service: Service, layer: &str, allow: &[&str]) -> Package {
    Package {
        name: name.into(),
        id: name.into(),
        manifest: format!("{name}/Cargo.toml"),
        service,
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
    };
    let policy = Policy {
        schema_version: 1,
        packages,
        directions: BTreeMap::from([
            ("public".into(), vec!["core".into()]),
            ("core".into(), vec!["adapter".into()]),
            ("adapter".into(), vec![]),
        ]),
        isolated_services: vec![[AgentManager, EventGateway]],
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
                    row("a", AgentManager, source, &["b"]),
                    row("b", AgentManager, dest, &[]),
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
            row("a", AgentManager, "public", &[]),
            row("b", AgentManager, "adapter", &[]),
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
    for (a, b) in [(EventGateway, AgentManager), (AgentManager, EventGateway)] {
        let (mut ws, p) = fixture(
            vec![
                row("a", a, "bin", &["b", "via"]),
                row("b", b, "bin", &[]),
                row("via", Shared, "utility", &["b", "long"]),
                row("long", Shared, "utility", &["b"]),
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
            row("r", Runtime, "runtime", &["wire", "peer"]),
            row("wire", Shared, "wire", &["a"]),
            row("a", AgentManager, "core", &["r"]),
            row("peer", Runtime, "runtime", &[]),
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
fn helper_and_gateway_edges_are_deny_by_default() -> Result<(), String> {
    for (service, rule) in [
        (EventGateway, "gateway-tier"),
        (AgentManager, "helper-edge"),
    ] {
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
fn cycle_through_dev_and_narrow_gateway_exception() -> Result<(), String> {
    let (mut ws, p) = fixture(
        vec![
            row("a", EventGateway, "bin", &["b"]),
            row("b", EventGateway, "leaf", &["a"]),
        ],
        vec![edge("a", "b", Normal)],
    );
    assert!(rules(&ws, &p)?.is_empty());
    ws.edges.push(edge("b", "a", Dev));
    assert_eq!(rules(&ws, &p)?, ["cycle"]);
    let mut e = edge("b", "b", Dev);
    e.literal_self_dev = true;
    ws.edges = vec![e.clone()];
    assert!(rules(&ws, &p)?.is_empty());
    e.site.target = Some("cfg(unix)".into());
    ws.edges = vec![e];
    assert_eq!(rules(&ws, &p)?, ["cycle"]);
    Ok(())
}

#[test]
fn policy_must_have_unique_and_current_rows() -> Result<(), String> {
    let a = row("a", Shared, "helper", &[]);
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
    let mut core = row("lib", EventGateway, "core", &[]);
    core.schema_gate = Some("api".into());
    let mut leaf = row("consumer", EventGateway, "leaf", &["lib"]);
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
            row("a", AgentManager, "public", &[]),
            row("b", AgentManager, "core", &[]),
            row("c", AgentManager, "adapter", &[]),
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
    let mut wire = row("wire", Shared, "wire", &[]);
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
