"""sismatic.direct: drive recorders directly over SSH, without sismatic-server.

    from sismatic.direct import Sis

    with Sis.from_file("inventory.yaml") as sis:
        sis.query("atrium-101", "firmware")

This dials recorders itself, so it bypasses everything the server guarantees:
one owner per device, group commands whose members act together, refusals
while recording. It suits a bench with no server. A fleet goes through
`sismatic.client`.

The compiled driver is the `sismatic-native` package, which `pip install
sismatic` installs on the platforms it is built for (`sismatic._platforms`).
Elsewhere this module raises `ImportError`, and `sismatic.client` still works.
"""

from __future__ import annotations

import platform
import sys
from typing import TYPE_CHECKING

from .._platforms import PLATFORMS, supported

try:
    from sismatic_native import Alarm, RecordingEvent, Sis
except ImportError as e:
    implementation = platform.python_implementation()
    machine = platform.machine()
    if supported(sys.platform, machine, implementation):
        reason = (
            f"the compiled driver (sismatic-native) is not installed, or failed to load: {e}. "
            "Reinstall sismatic, which installs it on this platform"
        )
    else:
        built = ", ".join(f"{system}/{arch}" for system, arch in PLATFORMS)
        reason = (
            f"the direct driver has no build for this platform ({implementation} on "
            f"{sys.platform}/{machine}); it is built for CPython on {built}. "
            "sismatic.client works here"
        )
    raise ImportError(f"sismatic.direct: {reason}.", name=__name__) from e

if TYPE_CHECKING:
    # The instruction names as `Literal` types. They exist in the type stub
    # only, so a type checker sees them and a running program does not.
    from sismatic_native import CommandName, QueryName, RegisterName  # noqa: F401

__all__ = ["Alarm", "RecordingEvent", "Sis"]
