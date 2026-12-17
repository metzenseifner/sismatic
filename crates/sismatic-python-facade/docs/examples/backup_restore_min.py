#!/usr/bin/env python3
"""Back up every readable field to JSON; restore the writable ones.

    python backup_restore_min.py backup  devices.yaml snapshot.json
    python backup_restore_min.py restore devices.yaml snapshot.json

Field names are read at runtime from the type stub shipped with the
compiled driver (the `sismatic-native` package behind `sismatic.direct`),
so new fields are picked up on upgrade. Restore writes only
the metadata registers (title, presenter, ...); other keys are ignored, and
deleting a key leaves that register untouched.
"""

import ast
import json
import pathlib
import sys

import sismatic_native
from sismatic.direct import Sis


def names(literal: str) -> list[str]:
    """The strings in `<literal> = Literal[...]` from the installed stub."""
    stub = pathlib.Path(sismatic_native.__file__).with_name("__init__.pyi")
    for node in ast.parse(stub.read_text()).body:
        if isinstance(node, ast.Assign) and node.targets[0].id == literal:
            return [e.value for e in node.value.slice.elts]
    raise SystemExit(f"{literal} not found in {stub}")


def plain(v):
    return [{"name": a.name, "level": a.level} for a in v] if isinstance(v, list) else v


def backup(sis: Sis, path: str) -> None:
    snapshot = {}
    for dev in sorted(sis.ids()):
        snapshot[dev] = {}
        for q in names("QueryName"):
            try:
                snapshot[dev][q] = plain(sis.query(dev, q))
            except Exception as e:  # unsupported on this model, or unreachable
                print(f"[{dev}] {q}: {e}", file=sys.stderr)
    pathlib.Path(path).write_text(json.dumps(snapshot, indent=2, ensure_ascii=False) + "\n")


def restore(sis: Sis, path: str) -> None:
    writable = set(names("RegisterName"))
    for dev, fields in json.loads(pathlib.Path(path).read_text()).items():
        for reg, value in fields.items():
            if reg in writable and sis.query(dev, reg) != value:
                print(f"[{dev}] {reg} = {value!r}", file=sys.stderr)
                sis.register(dev, reg, value)


if __name__ == "__main__":
    cmd, config, path = sys.argv[1:4]
    with Sis.from_file(config) as sis:
        {"backup": backup, "restore": restore}[cmd](sis, path)
