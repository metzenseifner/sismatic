"""sismatic: drive Extron SIS recorders, through sismatic-server or directly.

    from sismatic import Client          # through sismatic-server's HTTP API
    from sismatic.direct import Sis      # straight to a recorder over SSH

`sismatic.client` is pure Python and works on every platform. `sismatic.direct`
needs the compiled driver, which `pip install sismatic` adds where it is built
(see `sismatic.direct`). Importing this package, or `sismatic.client`, never
loads the driver: fleet code cannot reach a recorder past the server by
accident.
"""

from __future__ import annotations

from .client import (
    ApiError,
    BadRequest,
    Client,
    Conflict,
    DecodeError,
    DeviceError,
    NotFound,
    ServerError,
    SismaticError,
    TransportError,
    Unreachable,
    WaitTimeout,
    WriteCanceled,
    WriteError,
    WriteFailed,
    __version__,
)

# The direct driver's classes lived at the top of this package before it held
# the HTTP client too. They are not aliased: an old import fails at once, with
# the new spelling in the error.
_MOVED = frozenset({"Sis", "Alarm", "RecordingEvent"})


def __getattr__(name: str) -> object:
    if name in _MOVED:
        raise AttributeError(
            f"sismatic.{name} is now sismatic.direct.{name}: "
            f"use `from sismatic.direct import {name}`"
        )
    raise AttributeError(f"module 'sismatic' has no attribute {name!r}")


__all__ = [
    "ApiError",
    "BadRequest",
    "Client",
    "Conflict",
    "DecodeError",
    "DeviceError",
    "NotFound",
    "ServerError",
    "SismaticError",
    "TransportError",
    "Unreachable",
    "WaitTimeout",
    "WriteCanceled",
    "WriteError",
    "WriteFailed",
    "__version__",
]
