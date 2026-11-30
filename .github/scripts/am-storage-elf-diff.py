#!/usr/bin/env python3
"""Capture bounded evidence for mismatching Linux ELF release binaries."""
import bisect
import hashlib
import json
from pathlib import Path
import struct
import sys


class Elf:
    def __init__(self, path):
        self.data = path.read_bytes()
        if self.data[:6] != b'\x7fELF\x02\x01':
            raise ValueError('Expected a little-endian ELF64 release binary')
        header = struct.unpack_from('<16sHHIQQQIHHHHHH', self.data)
        table_offset, entry_size, count, names_index = header[6], header[11], header[12], header[13]
        self.sections = [struct.unpack_from('<IIQQQQIIQQ', self.data, table_offset + index * entry_size) for index in range(count)]
        names = self.bytes(self.sections[names_index])
        self.section_names = [self.string(names, section[0]) for section in self.sections]
        self.by_name = dict(zip(self.section_names, self.sections))
        symbol_table = self.by_name['.symtab']
        strings = self.bytes(self.sections[symbol_table[6]])
        records = self.bytes(symbol_table)
        self.symbols = []
        for offset in range(0, len(records), symbol_table[9]):
            name, info, _, section, address, size = struct.unpack_from('<IBBHQQ', records, offset)
            self.symbols.append({'name': self.string(strings, name), 'name_offset': name, 'section': section, 'address': address, 'size': size, 'type': info & 15})
        self.by_section = {}
        for symbol in self.symbols:
            if symbol['name'] and symbol['address']:
                self.by_section.setdefault(symbol['section'], []).append(symbol)
        for symbols in self.by_section.values():
            symbols.sort(key=lambda symbol: symbol['address'])

    @staticmethod
    def string(data, offset):
        end = data.find(b'\0', offset)
        return data[offset:end if end >= 0 else len(data)].decode('utf-8', errors='backslashreplace')

    def bytes(self, section):
        return self.data[section[4]:section[4] + section[5]] if section[1] != 8 else b''

    def context(self, name, offset):
        section = self.by_name[name]
        if name == '.symtab':
            index = offset // section[9]
            return {'symbol_index': index, 'symbol': self.symbols[index]} if index < len(self.symbols) else None
        if name == '.strtab':
            data = self.bytes(section)
            start = data.rfind(b'\0', 0, offset) + 1
            indices = [index for index, symbol in enumerate(self.symbols) if symbol['name_offset'] == start]
            return {'string_offset': start, 'string': self.string(data, start)[:256], 'symbol_indices': indices[:16]}
        section_index = self.section_names.index(name)
        address = section[3] + offset
        symbols = self.by_section.get(section_index, [])
        starts = [symbol['address'] for symbol in symbols]
        position = bisect.bisect_right(starts, address)
        if position:
            symbol = symbols[position - 1]
            return {'address': address, 'nearest_symbol': symbol, 'offset_in_symbol': address - symbol['address'], 'inside_symbol': address < symbol['address'] + symbol['size']}
        return {'address': address}


def compare(warm, clean):
    result = {}
    for name in sorted(warm.by_name.keys() | clean.by_name.keys()):
        if name not in warm.by_name or name not in clean.by_name:
            result[name] = {'present_warm': name in warm.by_name, 'present_clean': name in clean.by_name}
            continue
        left, right = warm.bytes(warm.by_name[name]), clean.bytes(clean.by_name[name])
        if left == right:
            continue
        spans, start, changed, span_count = [], None, 0, 0
        def finish(end):
            nonlocal span_count, start
            span_count += 1
            if len(spans) < 64:
                sample_end = min(end, start + 32)
                spans.append({'section_offset': start, 'file_offset_warm': warm.by_name[name][4] + start, 'file_offset_clean': clean.by_name[name][4] + start, 'length': end - start, 'warm_hex': left[start:sample_end].hex(), 'clean_hex': right[start:sample_end].hex(), 'warm_context': warm.context(name, start), 'clean_context': clean.context(name, start)})
            start = None
        for offset, (a, b) in enumerate(zip(left, right)):
            if a != b:
                changed += 1
                if start is None:
                    start = offset
            elif start is not None:
                finish(offset)
        if start is not None:
            finish(min(len(left), len(right)))
        result[name] = {'size_warm': len(left), 'size_clean': len(right), 'changed_overlapping_bytes': changed, 'differing_spans': span_count, 'samples': spans}
    return result


warm, clean = (Elf(Path(name)) for name in sys.argv[1:3])
receipt = {'warm_sha256': hashlib.sha256(warm.data).hexdigest(), 'clean_sha256': hashlib.sha256(clean.data).hexdigest(), 'sections': compare(warm, clean)}
Path(sys.argv[3]).write_text(json.dumps(receipt, indent=2) + '\n')
