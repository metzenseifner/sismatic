"""Assemble the evidence of the architecture guide (default.nix, "assembly").

Reads the spec that default.nix computed, plus the outputs of the cargo, clippy
and cargo-deny runs it built, and writes evidence.json: { evidence, values,
tables }. Fails when a run's output lacks what the guide shows from it, or when
`cargo metadata` and lib.nix disagree on the internal edges.

    python3 combine.py <spec.json> <evidence.json>
"""

import difflib
import json
import re
import sys
from pathlib import Path

spec = json.loads(Path(sys.argv[1]).read_text())
out_path = Path(sys.argv[2])

# cargo-deny draws frames with box-drawing characters that Latin Modern Mono
# lacks; ASCII keeps the PDF and the site the same.
BOX = str.maketrans({"┌": "+", "─": "-", "│": "|", "━": "=", "└": "`", "├": "|", "╭": "+", "╰": "`", "┬": "+", "┴": "+"})


def fail(message):
    sys.exit(f"evidence: {message}")


def run(name):
    """Output (normalized) and exit status of a built run."""
    d = Path(spec["builds"][name])
    text = (d / "output").read_text().translate(BOX)
    text = "\n".join(line.rstrip() for line in text.splitlines())
    status_file = d / "status"
    status = int(status_file.read_text()) if status_file.exists() else 0
    return text, status


def block(name, start, stop=None, count=None):
    """Lines of a run's output from the first line matching `start` to the
    first later line matching `stop` (inclusive), or `count` lines."""
    lines, _ = run(name)
    lines = lines.splitlines()
    for i, line in enumerate(lines):
        if re.search(start, line):
            if count is not None:
                return "\n".join(lines[i : i + count])
            for j in range(i + 1, len(lines)):
                if re.search(stop, lines[j]):
                    return "\n".join(lines[i : j + 1])
            fail(f"{name}: no line matching {stop!r} after {start!r}")
    fail(f"{name}: no line matching {start!r} in its output:\n{lines[:40]}")


def verdict(name):
    """Which tool rejects a built run, for the mutation table."""
    text, status = run(name)
    if "use of a disallowed type" in text:
        return "clippy `disallowed_types`"
    if "cyclic package dependency" in text:
        return "Cargo: `cyclic package dependency`"
    m = re.search(r"error\[([a-z-]+)\]", text)
    if m:
        return f"cargo-deny `{m.group(1)}`"
    if status == 0:
        return "passes"
    fail(f"{name}: failed without an error the guide names (status {status})")


def deny(name):
    text, status = run(name)
    if "error[banned]" in text:
        return "`error[banned]`"
    if status == 0:
        return "passes"
    fail(f"{name}: cargo-deny failed without error[banned] (status {status}):\n{text[-2000:]}")


evidence = {}
for key, value in spec["evidence"].items():
    if isinstance(value, dict) and "diff" in value:
        old, new = value["diff"]["old"], value["diff"]["new"]
        lines = difflib.unified_diff(old.splitlines(), new.splitlines(), "Cargo.toml", "Cargo.toml", n=0, lineterm="")
        evidence[key] = "\n".join(l for l in lines if not l.startswith(("---", "+++")))
    else:
        evidence[key] = value

evidence["M9"] = block("M9", r"use of a disallowed type", r"= note:")
evidence["M10"] = block("M10", r"^error\[banned\]", count=5)
evidence["M11"] = block("M11", r"^error\[exact-features-mismatch\]", count=5)
evidence["W5d"] = block("W5d", r"^warning\[unmatched-wrapper\]", r"^error\[banned\]")


def lines(name, pattern):
    """The lines of a run's output matching `pattern`, without their indentation.
    Only these are kept: the rest (compile progress, timestamps) differs
    between two builds of the same run."""
    found = [l.strip() for l in run(name)[0].splitlines() if re.search(pattern, l)]
    if not found:
        fail(f"{name}: no line matching {pattern!r}")
    return "\n".join(found)


# Runs the guide only quotes from.
evidence["D0-noself"] = lines("D0-noself", r"was not marked as a wrapper")
evidence["C1"] = lines("C1", r"cyclic package dependency")
evidence["P1"] = lines("P1", r"are never used")
evidence["P2"] = lines("P2", r"^error\[")
evidence["K0-nohead"] = lines("K0-nohead", r"called on an empty list")
evidence["T1"] = lines("T1", r"did not match|matches no")
evidence["T2"] = lines("T2", r"^\S*\s*sismatic-|^sismatic-")

values = dict(spec["values"])
values["P4:verdict"] = "passes" if deny("P4") == "passes" else "fails"
values["P4b:verdict"] = "passes" if deny("P4b") == "passes" else "fails"

# The internal edges by `cargo metadata`, against lib.nix's.
text, status = run("edges")
if status != 0:
    fail(f"cargo metadata failed:\n{text[-2000:]}")
metadata = json.loads(text[text.index("{") :])
members = set(spec["members"])
cargo_edges = set()
for package in metadata["packages"]:
    if package["name"] not in members:
        continue
    for dependency in package["dependencies"]:
        if dependency["name"] in members and dependency["name"] != package["name"]:
            cargo_edges.add(f'{package["name"]} {dependency["name"]} {dependency["kind"] or "normal"}')
if sorted(cargo_edges) != spec["lintEdges"]:
    diff = "\n".join(difflib.unified_diff(spec["lintEdges"], sorted(cargo_edges), "lib.nix", "cargo metadata", lineterm=""))
    fail(f"cargo metadata and lib.nix disagree on the internal edges:\n{diff}")
values["cargo-metadata-internal-edges"] = str(len(cargo_edges))

# The clippy probe: each diagnostic belongs to the row_* function it points into.
probe_text, _ = run("clippy-probe")
m = re.search(r"^clippy (\S+)", probe_text, re.M)
if not m:
    fail("the clippy probe printed no version")
values["clippy-version"] = m.group(1)
hits = {}  # (crate, line) -> set of lints
for lint, crate, line in re.findall(
    r"use of a disallowed (type|method) `[^`]*`\n\s*--> ([\w-]+)/src/lib\.rs:(\d+):", probe_text
):
    hits.setdefault((crate, int(line)), set()).add(lint)


def row_hits(crate, fn):
    source = Path(spec["probeSrc"], crate, "src", "lib.rs").read_text().splitlines()
    starts = [i + 1 for i, l in enumerate(source) if re.match(r"(#\[|pub fn row_)", l)]
    begin = next((i + 1 for i, l in enumerate(source) if l.startswith(f"pub fn {fn}(") or l.startswith(f"pub fn {fn}<")), None)
    if begin is None:
        fail(f"clippy probe: {crate} has no function {fn}")
    # An attribute line directly above the function belongs to it.
    if begin > 1 and source[begin - 2].startswith("#["):
        begin -= 1
    end = min([s for s in starts if s > begin] + [len(source) + 1]) - 1
    found = set()
    for (c, line), lints in hits.items():
        if c == crate and begin <= line <= end:
            found |= lints
    return found


probe_rows = []
for row in spec["probeRows"]:
    found = row_hits(row.get("crate", "consumer"), row["fn"])
    if "type" in found:
        result = "reports it"
    elif "method" in found:
        result = "silent (`disallowed-methods` reports the call)"
    else:
        result = "silent"
    probe_rows.append([row["form"], result])

tables = dict(spec["tables"])
tables["clippy-probe"] = {"header": ["How the consumer names the denied port", "`disallowed-types`{.role-port}"], "rows": probe_rows}


def fill(cell):
    cell = re.sub(r"@@verdict:([\w-]+)@@", lambda m: verdict(m.group(1)), cell)
    return re.sub(r"@@deny:([\w-]+)@@", lambda m: deny(m.group(1)), cell)


for table in tables.values():
    table["rows"] = [[fill(c) for c in row] for row in table["rows"]]

out_path.write_text(json.dumps({"evidence": evidence, "values": values, "tables": tables}, indent=1, sort_keys=True))
