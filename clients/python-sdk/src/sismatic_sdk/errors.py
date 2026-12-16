"""What can go wrong, one exception class per thing a caller acts on differently.

Every refusal the server sends is an `ApiError` subclass chosen by the
server's `code`, carrying that code, the `rejection` (which admission rule
refused a write) and the server's message unchanged. The message is written
to be acted on: a group id sent to a device route names the route that would
have worked.

The write outcomes are separate classes because a `202 Accepted` is not a
result. `WriteFailed` and `WriteCanceled` stay apart for the reason the
server's `WriteStatus` gives: a failure says retry or chase the recorder; a
cancellation says the recorder left the fleet and a retry would only produce a
404.
"""

from __future__ import annotations

from collections.abc import Sequence
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from ._models import WriteRecord


class SismaticError(Exception):
    """The base of every error this package raises."""


class Unreachable(SismaticError):
    """No connection could be made; the request was never sent."""


class TransportError(SismaticError):
    """The connection broke or timed out after the request may have been sent."""


class DecodeError(SismaticError):
    """The server sent a body this client cannot read (a version mismatch?)."""


class ApiError(SismaticError):
    """The server answered with an error status."""

    def __init__(
        self,
        status: int,
        message: str,
        code: str | None = None,
        rejection: str | None = None,
    ) -> None:
        super().__init__(f"{message} ({status}{' ' + code if code else ''})")
        self.status = status
        self.message = message
        self.code = code
        self.rejection = rejection


class NotFound(ApiError):
    """No device, group, write or field by that name (`unknown_device`, `not_found`)."""


class BadRequest(ApiError):
    """The request was refused as malformed (`bad_instruction`, `bad_request`)."""


class Conflict(ApiError):
    """Refused by the target's state; `rejection` says which rule (`conflict`)."""


class DeviceError(ApiError):
    """The device was reached and the exchange failed (`device_error`)."""


class ServerError(ApiError):
    """The server failed (`internal`), or answered 5xx without a code."""


_BY_CODE: dict[str, type[ApiError]] = {
    "unknown_device": NotFound,
    "not_found": NotFound,
    "bad_instruction": BadRequest,
    "bad_request": BadRequest,
    "conflict": Conflict,
    "unsupported_schema_version": Conflict,
    "device_error": DeviceError,
    "internal": ServerError,
}

_BY_STATUS: dict[int, type[ApiError]] = {
    400: BadRequest,
    404: NotFound,
    409: Conflict,
    502: DeviceError,
}


def api_error(status: int, message: str, code: str | None, rejection: str | None) -> ApiError:
    """The `ApiError` subclass for this answer."""
    cls = _BY_CODE.get(code or "") or _BY_STATUS.get(status) or (
        ServerError if status >= 500 else ApiError
    )
    return cls(status, message, code, rejection)


class WriteError(SismaticError):
    """A followed write did not succeed. `records` holds every write of the
    submission as last seen, so a caller can see which members succeeded."""

    def __init__(self, message: str, records: Sequence[WriteRecord]) -> None:
        super().__init__(message)
        self.records = list(records)


class WriteFailed(WriteError):
    """At least one write failed for good."""


class WriteCanceled(WriteError):
    """At least one write was canceled because its device left the fleet."""


class WaitTimeout(WriteError):
    """The wait ran out; the writes are still queued and can be followed."""
