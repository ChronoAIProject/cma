"""Compare Cargo's resolved third-party inputs across two workspace trees."""

import json
import subprocess


def resolve(root, all_features=False, env=None):
    command = [(env or {}).get("CARGO", "cargo"), "metadata", "--locked", "--format-version", "1",
               "--manifest-path", str(root / "api/Cargo.toml")]
    if all_features:
        command.append("--all-features")
    return json.loads(subprocess.run(command, cwd=root / "api", env=env, capture_output=True,
                                     check=True, timeout=180).stdout)


def inputs(metadata, names, production=False):
    # Cargo IDs for local packages contain absolute paths. Compare member
    # names across checkouts. External IDs include the source and version.
    members = set(metadata["workspace_members"])
    packages = {p["id"]: p for p in metadata["packages"]}
    roots = {packages[i]["name"]: i for i in members}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    if set(roots) != names or len(roots) != len(members) or set(nodes) != set(packages):
        raise ValueError("inconsistent Cargo resolution")

    def identity(pkg):
        if pkg in members:
            return roots_inverse[pkg]
        if not packages[pkg]["source"]:
            raise ValueError("unclassified path dependency")
        return pkg

    roots_inverse = {i: name for name, i in roots.items()}
    records, edges = {}, {}
    for i, node in nodes.items():
        links = []
        edges[i] = set()
        for dep in node["deps"]:
            if not dep["dep_kinds"]:
                raise ValueError("missing dependency kinds")
            for kind in dep["dep_kinds"]:
                if production and kind["kind"] == "dev":
                    continue
                target = dep["pkg"]
                edges[i].add(target)
                links.append((dep["name"], identity(target), kind["kind"] or "", kind["target"] or ""))
        records[i] = (identity(i), tuple(sorted(node["features"])), tuple(sorted(links)))

    result = {}
    for name, root in roots.items():
        # Stop at other members. The selector follows the workspace edges
        # separately, including all dev edges for tests but none for images.
        pending = [root]
        seen = set()
        while pending:
            i = pending.pop()
            if i not in seen:
                seen.add(i)
                pending.extend(edges[i] - members)
        result[name] = frozenset(records[i] for i in seen)
    return result


def compare(old, new, names, current=None, env=None):
    tests, images = set(), set()
    for all_features in (False, True):
        before = resolve(old, all_features, env)
        after = resolve(new, all_features, env) if all_features or current is None else current
        for production, changed in ((False, tests), (True, images)):
            if all_features and production:
                continue
            a, b = (inputs(data, names, production) for data in (before, after))
            changed.update(name for name in names if a[name] != b[name])
    return tests, images
