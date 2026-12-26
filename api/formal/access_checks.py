"""Check that real calls in the access clients depend on their contracts."""
import shutil

from audit import require


def check_access_clients(work, crate, here, rules, params, run, failing_names):
    # Generate these controls from the audited function locations. A missing
    # assertion in any named client must be visible even when others fail.
    selected = [name for name, row in rules.items() if row["control"] == "access_clients"]
    require(selected, "missing access contracts")
    src = work / "access/src"
    shutil.copytree(crate / "src", src)
    clients = set()
    for name in selected:
        row = rules.pop(name)
        clients.add("client::" + row["client"])
        path = src / row["file"]
        lines = path.read_text().splitlines(keepends=True)
        index = int(row["lines"].split("-")[0]) - 2
        attr = lines[index]
        require("ensures " in attr and row["predicate"] + "(" in attr,
                "missing access statement " + name)
        lines[index] = attr.split("ensures ")[0] + "ensures true))]\n"
        path.write_text("".join(lines))
    with (src / "lib.rs").open("a") as f:
        f.write("\nextern crate self as cma_types;\nmod client;\n")
    for path in here.glob("*client*.rs"):
        shutil.copyfile(path, src / path.name)
    result = run(src.parent, params, ("assertion failed", "src/access_client.rs:"))
    missed = clients - failing_names(result)
    require(not missed, f"clients accepted missing access contracts: {missed}")
    print("rejected missing access contracts", ", ".join(sorted(clients)))
