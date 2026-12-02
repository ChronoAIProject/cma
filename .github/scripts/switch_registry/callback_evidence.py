"""Canonical evidence for the resolved dispatch graph and its inputs."""

import json
from dataclasses import astuple, replace

from ci_tracks.syntax import descendants
from effective_config_reads import compact

from .callback_flow import ENVIRONMENT, Analysis, References, Slot, arguments
from .contract_inputs import guard_inputs
from .dispatch import digest
from .source_index import ancestry


def adapter_items(index, read):
    return [
        item
        for item in index.by_file[read.site.path]
        if item.identity.qualified[-1] == read.site.symbol
        and item.node.type == "function_item"
        and any(
            node.type in {"call_expression", "macro_invocation"}
            and digest(compact(node).encode()) == read.fingerprint
            for node in descendants(item.node)
        )
    ]


def evidence(index, read, references):
    items = adapter_items(index, read)
    if not items:
        return (
            None,
            (),
            {(read.site.path, read.line, "dynamic read has no indexed adapter")},
        )
    analysis = Analysis(index, references)
    for item in items:
        analysis.guard(item)
        slot = Slot(item.identity, "adapter")
        analysis.function_references(item, slot)
        for call in descendants(item.node):
            if (
                call.type != "call_expression"
                or digest(compact(call).encode()) != read.fingerprint
            ):
                continue
            closure = next(
                (
                    parent
                    for parent in ancestry(call.parent)
                    if parent.type in {"closure_expression", "function_item"}
                ),
                None,
            )
            if closure is not None and closure.type == "closure_expression":
                analysis.record(item, closure, slot, "closure", "capture")
        head = item.node.child_by_field_name("return_type")
        if head is not None and (
            "RegisteredLookup<" in compact(head) or "FnMut(" in compact(head)
        ):
            analysis.function_references(item, slot, returned=True)
    analysis.finish()
    guard_inputs(index, analysis)
    guarded = sorted(
        (astuple(owner), tokens) for owner, tokens in analysis.items.items()
    )
    edges = sorted(astuple(edge) for edge in analysis.edges)
    build = sorted(
        {
            path
            for owner in analysis.items
            for path in index.build_inputs.get(owner.qualified[0], ())
        }
    )
    contract = digest(
        json.dumps([guarded, edges, build], separators=(",", ":")).encode()
    )
    return contract, analysis.invocations, analysis.errors


def check_environment_values(references):
    diagnostics = set()
    macro_reads = set()
    for name in ENVIRONMENT:
        for path, node in references.entries(name):
            parent = node.parent
            if (
                parent.type == "call_expression"
                and parent.child_by_field_name("function") == node
            ):
                continue
            args = node.next_named_sibling
            if (
                parent.type == "token_tree"
                and args is not None
                and args.type == "token_tree"
                and args.children[0].type == "("
            ):
                values = arguments(args)
                if len(values) == 1 and values[0].type in {
                    "string_literal",
                    "raw_string_literal",
                }:
                    macro_reads.add((path, values[0]))
                    continue
            diagnostics.add(
                (path, node.start_point.row + 1, "unmodeled environment function value")
            )
    return diagnostics, macro_reads


def dispatch_evidence(index, reads):
    references = References(index)
    diagnostics, macro_reads = check_environment_values(references)
    observations = []
    invocations = set()
    cache = {}
    for read in reads:
        if read.keys is not None:
            observations.append(read)
            continue
        adapters = adapter_items(index, read)
        identity = (tuple(sorted(item.identity for item in adapters)), read.fingerprint)
        if identity not in cache:
            cache[identity] = evidence(index, read, references)
        contract, calls, errors = cache[identity]
        invocations.update(calls)
        diagnostics.update(errors)
        observations.append(
            replace(read, dispatch_digest=contract if not errors else None)
        )
    return (
        observations,
        invocations,
        macro_reads,
        tuple(
            f"{path}:{line}: incomplete switch callback analysis: {reason}"
            for path, line, reason in sorted(diagnostics)
        ),
    )
