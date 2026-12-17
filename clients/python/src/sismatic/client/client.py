"""The client: a sismatic-server, its scopes, and handles on devices and groups."""

from __future__ import annotations

import time
import uuid
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from typing import Any, Generic, Literal, TypeVar

import httpx
from pydantic import BaseModel

from . import _models as m
from ._fields import MetadataField, ReadField, SettingField
from ._transport import DEFAULT_HOST, Transport, path, raise_for
from .errors import BadRequest, DecodeError, NotFound, WaitTimeout, WriteCanceled, WriteFailed

T = TypeVar("T", bound=BaseModel)

_SETTLED = {"succeeded", "failed", "canceled"}


def _state(record: m.WriteRecord) -> str:
    return str(record.status.state)


def _load(model: type[T], data: Any) -> T:
    try:
        return model.model_validate(data)
    except ValueError as e:
        raise DecodeError(f"the server's {model.__name__} did not validate: {e}") from e


@dataclass(frozen=True)
class Submission:
    """An accepted write request: the server's `202`, and the key it was sent under.

    Repeat `idempotency_key` to retry the same request safely, even from
    another process; the server returns these same writes for it.
    """

    client: Client = field(repr=False)
    idempotency_key: str
    acceptance: m.Acceptance

    @property
    def ids(self) -> list[str]:
        """One write id per target device."""
        return [w.id for w in self.acceptance.writes]

    @property
    def batch(self) -> str | None:
        """Set when a group's members were admitted to act together."""
        return self.acceptance.batch

    def wait(self, timeout: float = 30.0) -> list[m.WriteRecord]:
        """Follow every write until it settles; see `Client.wait`."""
        return self.client.wait(self.ids, timeout=timeout)


Kind = Literal["devices", "groups"]


class _Target:
    """What device and group handles share: one id in one route space."""

    _space: Kind

    def __init__(self, client: Client, id: str) -> None:
        self.client = client
        self.id = id

    def __repr__(self) -> str:
        return f"{type(self).__name__}({self.id!r})"

    def _reads(self, *tail: str) -> str:
        return path("v1", "reads", self._space, self.id, *tail)

    def _writes(self, *tail: str) -> str:
        return path("v1", "writes", self._space, self.id, *tail)

    def _submit(
        self, method: str, tail: Sequence[str], body: Any = None, key: str | None = None
    ) -> Submission:
        key = key or str(uuid.uuid4())
        data = self.client._t.json(method, self._writes(*tail), json=body, key=key)
        return Submission(self.client, key, _load(m.Acceptance, data))

    def start_recording(self, *, key: str | None = None) -> Submission:
        """Start recording. Refused (`Conflict`) if already recording."""
        return self._submit("POST", ("recording", "start"), key=key)

    def stop_recording(self, *, key: str | None = None) -> Submission:
        """Stop the recording in progress."""
        return self._submit("POST", ("recording", "stop"), key=key)

    def pause_recording(self, *, key: str | None = None) -> Submission:
        """Pause the recording in progress."""
        return self._submit("POST", ("recording", "pause"), key=key)

    def reboot(self, *, key: str | None = None) -> Submission:
        """Reboot. Refused while recording, since it would end the take."""
        return self._submit("POST", ("reboot",), key=key)

    def set_metadata(self, field: MetadataField, value: str, *, key: str | None = None) -> Submission:
        """Write a metadata field such as `title`. Refused while recording."""
        return self._submit("PUT", ("metadata", field), {"value": value}, key)

    def set_setting(self, field: SettingField, value: str, *, key: str | None = None) -> Submission:
        """Write a device setting."""
        return self._submit("PUT", ("settings", field), {"value": value}, key)


def _narrow(where: str | None, filter: str | None) -> dict[str, Any]:
    return {"where": where, "filter": filter}


class Device(_Target):
    """One device, by id. Calls go to the `/devices/{id}` routes."""

    _space: Kind = "devices"

    def inspect(self) -> m.DeviceDetail:
        """The device's configuration and latest reads."""
        return _load(m.DeviceDetail, self.client._t.json("GET", path("v1", "inventory", "devices", self.id)))

    def fields(self, *, where: str | None = None, filter: str | None = None) -> m.ReadList:
        """The latest read of every field, from the server's store."""
        return _load(m.ReadList, self.client._t.json("GET", self._reads("fields"), params=_narrow(where, filter)))

    def field(self, name: ReadField, *, where: str | None = None, filter: str | None = None) -> m.Read:
        """The latest read of one field. `at` says when it was taken."""
        return _load(m.Read, self.client._t.json("GET", self._reads("fields", name), params=_narrow(where, filter)))

    def history(
        self,
        name: ReadField,
        *,
        start: str | None = None,
        end: str | None = None,
        limit: int | None = None,
        where: str | None = None,
        filter: str | None = None,
    ) -> m.ReadList:
        """The stored history of one field, newest first."""
        params = {"start": start, "end": end, "limit": limit, **_narrow(where, filter)}
        return _load(m.ReadList, self.client._t.json("GET", self._reads("fields", name, "history"), params=params))

    def recording(self) -> m.DeviceDesiredRecordingState:
        """The recording state the server has accepted, and its epoch."""
        return _load(m.DeviceDesiredRecordingState, self.client._t.json("GET", self._writes("recording")))

    def writes(self) -> m.WriteList:
        """The writes submitted to this device, newest first."""
        return _load(m.WriteList, self.client._t.json("GET", self._writes("history")))


class Group(_Target):
    """A device group, by id. Calls go to the `/groups/{id}` routes, and a
    write addresses every member."""

    _space: Kind = "groups"

    def inspect(self) -> m.GroupSummary:
        """The group's members and barrier."""
        return _load(m.GroupSummary, self.client._t.json("GET", path("v1", "inventory", "groups", self.id)))

    def fields(self, *, where: str | None = None, filter: str | None = None) -> m.GroupFieldStateList:
        """Every field across the members, and whether they agree."""
        return _load(m.GroupFieldStateList, self.client._t.json("GET", self._reads("fields"), params=_narrow(where, filter)))

    def field(self, name: ReadField, *, where: str | None = None, filter: str | None = None) -> m.GroupFieldState:
        """One field across the members."""
        return _load(m.GroupFieldState, self.client._t.json("GET", self._reads("fields", name), params=_narrow(where, filter)))

    def history(
        self,
        name: ReadField,
        *,
        start: str | None = None,
        end: str | None = None,
        limit: int | None = None,
        where: str | None = None,
        filter: str | None = None,
    ) -> m.GroupHistory:
        """The stored history of one field, per member."""
        params = {"start": start, "end": end, "limit": limit, **_narrow(where, filter)}
        return _load(m.GroupHistory, self.client._t.json("GET", self._reads("fields", name, "history"), params=params))

    def recording(self) -> m.GroupDesiredRecordingState:
        """The recording state the server has accepted, per member."""
        return _load(m.GroupDesiredRecordingState, self.client._t.json("GET", self._writes("recording")))

    def writes(self) -> m.GroupWriteList:
        """The writes submitted to the members, per member."""
        return _load(m.GroupWriteList, self.client._t.json("GET", self._writes("history")))


class _Scope:
    def __init__(self, client: Client) -> None:
        self._t = client._t


class Catalog(_Scope):
    """The names the server reads and writes."""

    def reads(self) -> m.FieldCatalog:
        return _load(m.FieldCatalog, self._t.json("GET", path("v1", "reads")))

    def writes(self) -> m.WritesCatalog:
        return _load(m.WritesCatalog, self._t.json("GET", path("v1", "writes")))


class Fleet(_Scope):
    """Reads across many devices or groups at once."""

    def devices(
        self,
        *,
        fields: Iterable[ReadField] | None = None,
        devices: Iterable[str] | None = None,
        group: str | None = None,
        where: str | None = None,
        filter: str | None = None,
        limit: int | None = None,
        after: str | None = None,
    ) -> m.FleetReads:
        params = {
            "fields": ",".join(fields) if fields is not None else None,
            "devices": ",".join(devices) if devices is not None else None,
            "group": group,
            "limit": limit,
            "after": after,
            **_narrow(where, filter),
        }
        return _load(m.FleetReads, self._t.json("GET", path("v1", "reads", "devices"), params=params))

    def groups(
        self,
        *,
        fields: Iterable[ReadField] | None = None,
        groups: Iterable[str] | None = None,
        sync: Literal["in_sync", "drifted", "unknown"] | None = None,
        where: str | None = None,
        filter: str | None = None,
        limit: int | None = None,
        after: str | None = None,
    ) -> m.FleetGroupReads:
        params = {
            "fields": ",".join(fields) if fields is not None else None,
            "groups": ",".join(groups) if groups is not None else None,
            "sync": sync,
            "limit": limit,
            "after": after,
            **_narrow(where, filter),
        }
        return _load(m.FleetGroupReads, self._t.json("GET", path("v1", "reads", "groups"), params=params))


def _object(body: Mapping[str, Any], what: str) -> dict[str, Any]:
    if not isinstance(body, Mapping):
        raise TypeError(f"{what} must be a mapping")
    return dict(body)


class Inventory(_Scope):
    """The devices and groups the server manages."""

    def devices(self) -> m.DeviceList:
        return _load(m.DeviceList, self._t.json("GET", path("v1", "inventory", "devices")))

    def add_device(self, device: Mapping[str, Any]) -> m.DeviceSummary:
        """Add a device: `host` is required; the other keys are a devices-file entry's."""
        data = self._t.json("POST", path("v1", "inventory", "devices"), json=_object(device, "a device"))
        return _load(m.DeviceSummary, data)

    def replace_device(self, id: str, device: Mapping[str, Any]) -> m.DeviceSummary:
        data = self._t.json("PUT", path("v1", "inventory", "devices", id), json=_object(device, "a device"))
        return _load(m.DeviceSummary, data)

    def remove_device(self, id: str) -> m.Removed:
        """Remove a device. Its queued writes are canceled."""
        return _load(m.Removed, self._t.json("DELETE", path("v1", "inventory", "devices", id)))

    def groups(self) -> m.GroupList:
        return _load(m.GroupList, self._t.json("GET", path("v1", "inventory", "groups")))

    def add_group(self, group: Mapping[str, Any]) -> m.GroupSummary:
        """Add a group: `devices` is required."""
        data = self._t.json("POST", path("v1", "inventory", "groups"), json=_object(group, "a group"))
        return _load(m.GroupSummary, data)

    def replace_group(self, id: str, group: Mapping[str, Any]) -> m.GroupSummary:
        data = self._t.json("PUT", path("v1", "inventory", "groups", id), json=_object(group, "a group"))
        return _load(m.GroupSummary, data)

    def remove_group(self, id: str) -> None:
        """Remove a group. Its member devices stay."""
        raise_for(self._t.send("DELETE", path("v1", "inventory", "groups", id)))

    def export(
        self,
        format: Literal["toml", "yaml", "json"] = "toml",
        *,
        include_secrets: bool = False,
        promote_auto_disabled_fields_to_disabled_fields: bool = False,
    ) -> str:
        """The running inventory as a devices file. Passwords are left out
        unless `include_secrets`."""
        params = {
            "format": format,
            "include_secrets": "true" if include_secrets else None,
            "promote_auto_disabled_fields_to_disabled_fields": "true"
            if promote_auto_disabled_fields_to_disabled_fields
            else None,
        }
        resp = self._t.send("GET", path("v1", "inventory", "config", "export"), params=params)
        raise_for(resp)
        return resp.text

    def reset(self) -> m.DeviceList:
        """Drop every runtime change and go back to the devices file."""
        return _load(m.DeviceList, self._t.json("POST", path("v1", "inventory", "config", "reset")))


class Config(_Scope):
    """The server's own settings."""

    def show(self) -> m.ConfigDocument:
        return _load(m.ConfigDocument, self._t.json("GET", path("v1", "config")))

    def patch(self, patch: Mapping[str, Any]) -> m.ConfigDocument:
        """Change some settings; refused whole if any part is refused."""
        data = self._t.json("PATCH", path("v1", "config"), json=_object(patch, "a config patch"))
        return _load(m.ConfigDocument, data)

    def reload(self) -> m.ConfigDocument:
        """Read the server's config file again."""
        return _load(m.ConfigDocument, self._t.json("POST", path("v1", "config", "reload")))


class Writes(_Scope):
    """Following writes by id."""

    def get(self, id: str) -> m.WriteRecord:
        return _load(m.WriteRecord, self._t.json("GET", path("v1", "writes", id)))


class Client:
    """A client of one sismatic-server.

    `host` is spelled as `sisctl --host` takes it: `http://HOST:PORT`,
    `HOST:PORT`, `unix:///PATH`, or a bare `/PATH`. Use it as a context
    manager, or call `close()`.

    Nothing this client does reaches a recorder except through the server:
    reads come from the server's store, and writes are queued by it.

    A metadata or setting name the server's `GET /v1/writes` catalog does not
    list is refused by the server with `BadRequest`, and nothing is queued.
    """

    def __init__(
        self,
        host: str = DEFAULT_HOST,
        *,
        timeout: float = 10.0,
        attempts: int = 3,
        backoff: float = 0.15,
        headers: Mapping[str, str] | None = None,
        auth: httpx.Auth | None = None,
        transport: httpx.BaseTransport | None = None,
    ) -> None:
        self._t = Transport(
            host,
            timeout=timeout,
            attempts=attempts,
            backoff=backoff,
            headers=headers,
            auth=auth,
            transport=transport,
        )
        self.catalog = Catalog(self)
        self.fleet = Fleet(self)
        self.inventory = Inventory(self)
        self.config = Config(self)
        self.writes = Writes(self)

    def __enter__(self) -> Client:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()

    def close(self) -> None:
        self._t.close()

    @property
    def host(self) -> str:
        return self._t.host

    def health(self) -> bool:
        """Whether the server answers its health check."""
        raise_for(self._t.send("GET", "/health_check"))
        return True

    def server_version(self) -> str:
        """The server's build version, from its OpenAPI document."""
        doc = self._t.json("GET", "/api-docs/openapi.json")
        try:
            return str(doc["info"]["version"])
        except (KeyError, TypeError) as e:
            raise DecodeError("the OpenAPI document has no info.version") from e

    def device(self, id: str) -> Device:
        """A handle on one device. No request is made."""
        return Device(self, id)

    def group(self, id: str) -> Group:
        """A handle on one group. No request is made."""
        return Group(self, id)

    def target(self, id: str) -> Device | Group:
        """A handle on whatever `id` names, asking the inventory which.

        Devices and groups share one id namespace, so at most one matches.
        Raises `NotFound` when neither does.
        """
        try:
            self.device(id).inspect()
            return self.device(id)
        except NotFound:
            pass
        try:
            self.group(id).inspect()
            return self.group(id)
        except NotFound:
            raise NotFound(404, f"no device or group has the id {id!r}", "unknown_device") from None

    def wait(self, ids: Sequence[str], *, timeout: float = 30.0) -> list[m.WriteRecord]:
        """Poll writes until every one settles, or `timeout` seconds pass.

        Returns the records when all succeeded; each carries the device's echo
        in `status.value`. Raises `WriteFailed` if any failed, else
        `WriteCanceled` if any was canceled, else `WaitTimeout` with the
        records as last seen. A timeout cancels nothing.
        """
        deadline = time.monotonic() + timeout
        interval = 0.1
        seen: dict[str, m.WriteRecord] = {}
        while True:
            for id in ids:
                if id in seen and _state(seen[id]) in _SETTLED:
                    continue
                seen[id] = self.writes.get(id)
            records = [seen[id] for id in ids]
            if all(_state(r) in _SETTLED for r in records):
                return _outcome(records)
            left = deadline - time.monotonic()
            if left <= 0:
                open_ = ", ".join(f"{r.device} ({r.id})" for r in records if _state(r) not in _SETTLED)
                raise WaitTimeout(f"timed out waiting for {open_}; the writes are still queued", records)
            time.sleep(min(interval, left))
            interval = min(interval * 1.5, 1.0)


def _outcome(records: list[m.WriteRecord]) -> list[m.WriteRecord]:
    def reasons(state: str) -> str:
        return "; ".join(
            f"{r.device} ({r.id}): {getattr(r.status, 'reason', '')}"
            for r in records
            if _state(r) == state
        )

    if any(_state(r) == "failed" for r in records):
        raise WriteFailed(f"write failed: {reasons('failed')}", records)
    if any(_state(r) == "canceled" for r in records):
        raise WriteCanceled(f"write canceled: {reasons('canceled')}", records)
    return records


# The operation each `sisctl` operation maps to, by its name in
# `sisctl catalog ops`. The flake's e2e check asserts this covers every one.
OPERATIONS: dict[str, str] = {
    "health": "Client.health",
    "version": "Client.server_version",
    "catalog.reads": "Catalog.reads",
    "catalog.writes": "Catalog.writes",
    "catalog.ops": "OPERATIONS",
    "fleet.devices": "Fleet.devices",
    "fleet.groups": "Fleet.groups",
    "read.fields": "Device.fields / Group.fields",
    "read.field": "Device.field / Group.field",
    "read.history": "Device.history / Group.history",
    "record.start": "Device.start_recording / Group.start_recording",
    "record.stop": "Device.stop_recording / Group.stop_recording",
    "record.pause": "Device.pause_recording / Group.pause_recording",
    "record.status": "Device.recording / Group.recording",
    "meta.set": "Device.set_metadata / Group.set_metadata",
    "setting.set": "Device.set_setting / Group.set_setting",
    "reboot": "Device.reboot / Group.reboot",
    "write.inspect": "Writes.get",
    "write.wait": "Client.wait / Submission.wait",
    "write.history": "Device.writes / Group.writes",
    "device.list": "Inventory.devices",
    "device.inspect": "Device.inspect",
    "device.add": "Inventory.add_device",
    "device.update": "Inventory.replace_device",
    "device.rm": "Inventory.remove_device",
    "group.list": "Inventory.groups",
    "group.inspect": "Group.inspect",
    "group.add": "Inventory.add_group",
    "group.update": "Inventory.replace_group",
    "group.rm": "Inventory.remove_group",
    "inventory.export": "Inventory.export",
    "inventory.reset": "Inventory.reset",
    "config.show": "Config.show",
    "config.patch": "Config.patch",
    "config.reload": "Config.reload",
}
