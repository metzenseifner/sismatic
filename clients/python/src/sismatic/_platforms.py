"""The platforms sismatic-native has a wheel for: the one list.

Three readers, so the list cannot drift:

- `hatch_build.py` turns it into the environment marker on the `sismatic`
  wheel's dependency on `sismatic-native`, so pip installs the compiled driver
  exactly where a wheel for it exists, and never tries to compile Rust.
- `sismatic.direct` uses it to say why the driver is missing: no build for
  this platform, or a build that should be here and is not.
- The flake's `python-platforms` check compares it with the wheel matrix in
  .github/workflows/pipeline.yml.

Each Linux entry is built twice, for glibc (manylinux_2_28) and for musl
(musllinux_1_2); an environment marker cannot tell the two apart, so both must
exist. Values are as `sys.platform` and `platform.machine()` report them.
"""

from __future__ import annotations

PLATFORMS: tuple[tuple[str, str], ...] = (
    ("linux", "x86_64"),
    ("linux", "aarch64"),
    ("darwin", "arm64"),
)


def marker() -> str:
    """The PEP 508 environment marker that holds exactly on `PLATFORMS`.

    CPython only, because the wheels are `abi3`: the stable ABI of CPython.
    """
    each = " or ".join(
        f"(sys_platform == '{system}' and platform_machine == '{machine}')"
        for system, machine in PLATFORMS
    )
    return f"platform_python_implementation == 'CPython' and ({each})"


def supported(system: str, machine: str, implementation: str) -> bool:
    """Whether `marker()` holds for these values."""
    return implementation == "CPython" and (system, machine) in PLATFORMS
