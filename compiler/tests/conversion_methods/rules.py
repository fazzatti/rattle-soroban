"""Review the contract of every generated SDK conversion witness."""

import sys
from pathlib import Path


def annotate(work):
    by_guest = {}
    events = {
        f"clone_{i:03}" for i, row in enumerate((work / "operations.tsv").read_text().splitlines())
        if row.split("\t")[:2] == ["Clone", "events::Events"]
    }
    if len(events) != 1:
        raise ValueError("expected one Events clone witness")
    rows = (work / "conversions.tsv").read_text().splitlines()
    for row in rows:
        guest, method, src, dst = row.split("\t")
        # A malformed input can cause a conversion error. For a typed
        # identity copy there is nothing to decode after reading the input.
        fallible = method.startswith(("convert_", "try_from_")) and src != dst
        claim = "result.len() <= 1" if fallible else "result.len() == 1"
        by_guest.setdefault(guest, {})[method] = claim

    annotated = work / "annotated"
    annotated.mkdir()
    for guest, methods in by_guest.items():
        body = (work / "migrated" / f"reference-{guest}.rt").read_text()
        if body.count("pub fn ") != len(methods):
            raise ValueError(f"{guest} exports changed")
        for method, claim in methods.items():
            prefix = f"pub fn {method}("
            if body.count(prefix) != 1:
                raise ValueError(f"{guest} missing {method}")
            head, signature = body.split(prefix)
            signature, rest = signature.split("{", 1)
            decl, comment = signature.split("// TODO:", 1)
            if "\n" in comment.strip():
                raise ValueError(f"unexpected migration rules for {guest}.{method}")
            effects = "reads {}"
            if method in events:
                effects += "\n        emits { e.events().publish((37u32,), raw) }"
            body = head + prefix + decl + effects + "\n        ensures { " + claim + " }\n    {" + rest
        (annotated / f"{guest}.rt").write_text(body)


if __name__ == "__main__":
    annotate(Path(sys.argv[1]))
