"""sismatic-sdk: a Python client of sismatic-server's HTTP API.

    from sismatic_sdk import Client

    with Client("unix:///run/sismatic/sismatic.sock") as c:
        c.device("atrium-101").field("firmware")
        c.group("room-5").start_recording().wait(timeout=30)

Every call is a request to a running sismatic-server; nothing here can reach a
recorder any other way. For driving recorders directly on a lab bench, use the
`sismatic` package instead.
"""

from importlib.metadata import PackageNotFoundError, version

try:
    __version__ = version("sismatic-sdk")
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
