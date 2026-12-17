"""sismatic.client: drive recorders through sismatic-server's HTTP API.

    from sismatic.client import Client

    with Client("unix:///run/sismatic/sismatic.sock") as c:
        c.device("atrium-101").field("firmware")
        c.group("room-5").start_recording().wait(timeout=30)

Every call is a request to a running sismatic-server; nothing here can reach a
recorder any other way, and nothing here imports `sismatic.direct`, which
dials recorders itself. Pure Python: it works on every platform.
"""

from importlib.metadata import PackageNotFoundError, version

try:
    __version__ = version("sismatic")
except PackageNotFoundError:  # pragma: no cover - running from a checkout
    __version__ = "0+unknown"

from . import _models as models
from ._fields import CommandName, MetadataField, ReadField, SettingField
from .client import OPERATIONS, Client, Device, Group, Submission
from .errors import (
    ApiError,
    BadRequest,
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
)

__all__ = [
    "OPERATIONS",
    "ApiError",
    "BadRequest",
    "Client",
    "CommandName",
    "Conflict",
    "DecodeError",
    "Device",
    "DeviceError",
    "Group",
    "MetadataField",
    "NotFound",
    "ReadField",
    "ServerError",
    "SettingField",
    "SismaticError",
    "Submission",
    "TransportError",
    "Unreachable",
    "WaitTimeout",
    "WriteCanceled",
    "WriteError",
    "WriteFailed",
    "__version__",
    "models",
]
