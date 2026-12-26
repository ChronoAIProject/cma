"""Read unambiguous JSON for evidence and suite registrations."""

import json
import math

from refusals import Refusal


def check_utf8_strings(value):
    stack = [value]
    while stack:
        item = stack.pop()
        if isinstance(item, str):
            if not item.isascii():
                item.encode("utf-8")
        elif isinstance(item, list):
            stack.extend(item)
        elif isinstance(item, dict):
            stack.extend(item.keys())
            stack.extend(item.values())


def evidence_json(text, code, detail):
    def unique_fields(pairs):
        fields = dict(pairs)
        if len(fields) != len(pairs):
            raise ValueError("duplicate field")
        return fields

    def finite(token):
        value = float(token)
        if not math.isfinite(value):
            raise ValueError("non-finite value")
        return value

    try:
        value = json.loads(text, object_pairs_hook=unique_fields, parse_float=finite, parse_constant=finite)
        check_utf8_strings(value)
        return value
    except (ValueError, RecursionError) as error:
        raise Refusal(code, detail) from error


def evidence_file(path, code, detail):
    try:
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as error:
        raise Refusal(code, detail) from error
    return evidence_json(text, code, detail)
