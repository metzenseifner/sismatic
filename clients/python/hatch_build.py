"""Build-time metadata for `sismatic`: its version, and its exact dependency on
`sismatic-native` under the platform condition.

Both come from files the build already has, so neither is written down twice:
the version from the workspace's `[workspace.package] version` in Cargo.toml
(the version `sismatic-native` is built with too, by maturin), and the
platforms from `src/sismatic/_platforms.py`. The pin is exact because the two
are one release: a `sismatic` that loaded another version's driver could
disagree with it about any instruction.
"""

from __future__ import annotations

import pathlib
import re
import runpy
from typing import Any

from hatchling.metadata.plugin.interface import MetadataHookInterface

HERE = pathlib.Path(__file__).resolve().parent
CARGO_TOML = HERE.parent.parent / "Cargo.toml"
PLATFORMS_PY = HERE / "src" / "sismatic" / "_platforms.py"

# The plain dependencies. The flake's python-package check holds the client to
# exactly these two: an HTTP client and the models it decodes into.
DEPENDENCIES = ["httpx>=0.27,<1", "pydantic>=2.7,<3"]


def workspace_version() -> str:
    """The workspace's version, or, building from a source archive (which has
    no Cargo.toml), the version that archive's PKG-INFO records."""
    if CARGO_TOML.exists():
        text = CARGO_TOML.read_text()
        found = re.search(r'\[workspace\.package\]\s*\nversion = "([^"]+)"', text)
        if found is None:
            raise RuntimeError(f"no [workspace.package] version in {CARGO_TOML}")
        return found.group(1)
    pkg_info = HERE / "PKG-INFO"
    if pkg_info.exists():
        for line in pkg_info.read_text().splitlines():
            if line.startswith("Version: "):
                return line.removeprefix("Version: ").strip()
    raise RuntimeError(f"neither {CARGO_TOML} nor {pkg_info} gives a version")


def native_requirement(version: str) -> str:
    marker = runpy.run_path(str(PLATFORMS_PY))["marker"]()
    return f"sismatic-native=={version}; {marker}"


class CustomMetadataHook(MetadataHookInterface):
    def update(self, metadata: dict[str, Any]) -> None:
        version = workspace_version()
        metadata["version"] = version
        metadata["dependencies"] = [*DEPENDENCIES, native_requirement(version)]
