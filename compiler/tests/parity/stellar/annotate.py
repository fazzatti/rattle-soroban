"""Fill only pending rule slots in a pinned Stellar port, keeping its body intact."""

import re
import sys
from pathlib import Path


def annotate(source, review):
    pending = "// TODO: specify this method's effects and expected result."
    # A client trait can declare a method with the same name as an
    # export. Only definitions with pending clauses are candidates.
    functions = list(re.finditer(r"(?m)^[ \t]*(?:pub\s+)?fn\s+(\w+)\s*\(", source))
    slots = {}
    for i, function in enumerate(functions):
        end = functions[i + 1].start() if i + 1 < len(functions) else len(source)
        if source.count(pending, function.end(), end) == 1:
            name = function[1]
            if name in slots:
                raise ValueError(f"Ambiguous method {name}")
            slots[name] = source.index(pending, function.end(), end)
    patches = {}
    sections = review.strip().split("\n\n")
    for section in sections:
        header, clauses = section.split("\n", 1)
        if not re.fullmatch(r"fn \w+", header) or not clauses.strip():
            raise ValueError(f"Expected a method and rules, got {header!r}")
        name = header[3:]
        if name not in slots or name in patches:
            raise ValueError(f"Expected one pending rule slot for {name}")
        patches[name] = (slots[name], clauses)

    for offset, clauses in sorted(patches.values(), reverse=True):
        indent = source[source.rfind("\n", 0, offset) + 1 : offset]
        if indent.strip():
            raise ValueError("Expected a standalone migration marker")
        rules = clauses.replace("\n", "\n" + indent)
        source = source[:offset] + rules + source[offset + len(pending) :]
    if pending in source:
        raise ValueError("Missing review for a method")
    return source


if __name__ == "__main__":
    port, review = map(Path, sys.argv[1:])
    sys.stdout.write(annotate(port.read_text(), review.read_text()))
