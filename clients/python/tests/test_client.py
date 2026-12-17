"""The client against a scripted transport: URLs, keys, retries, errors, waiting."""

from __future__ import annotations

import json
from collections.abc import Callable

import httpx
import pytest

from sismatic import client as sdk
from sismatic.client import Client

ACCEPTED = {"batch": None, "writes": [{"id": "w-1", "device": "Hall A", "epoch": 1}]}


def record(state: str) -> dict:
    status: dict = {"state": state}
    if state == "succeeded":
        status["value"] = {"type": "ack", "value": "RcdrY1"}
    if state in ("failed", "canceled"):
        status["reason"] = "device said E12"
    return {
        "id": "w-1",
        "device": "Hall A",
        "intent": {"kind": "start_recording"},
        "batch": None,
        "epoch": 1,
        "status": status,
        "attempts": 1,
        "enqueued_at": "2026-12-15T00:00:00.000Z",
        "updated_at": "2026-12-15T00:00:00.000Z",
        "not_before": "2026-12-15T00:00:00.000Z",
    }


class Script:
    """Answers requests from a list, and keeps what it was sent."""

    def __init__(self, *answers: tuple[int, object]) -> None:
        self.answers = list(answers)
        self.seen: list[httpx.Request] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        self.seen.append(request)
        status, body = self.answers.pop(0)
        return httpx.Response(status, json=body)


def client(script: Callable[[httpx.Request], httpx.Response]) -> Client:
    return Client("http://sis.test:8080", transport=httpx.MockTransport(script), backoff=0)


def test_an_id_stays_one_path_segment() -> None:
    s = Script((404, {"error": "no device", "code": "unknown_device"}))
    with pytest.raises(sdk.NotFound):
        client(s).device("Hall A/1").inspect()
    assert s.seen[0].url.raw_path == b"/v1/inventory/devices/Hall%20A%2F1"


def test_a_retried_write_reuses_its_key() -> None:
    s = Script((503, {}), (202, ACCEPTED))
    sub = client(s).device("Hall A").start_recording()
    assert [r.method for r in s.seen] == ["POST", "POST"]
    assert s.seen[0].url.raw_path == b"/v1/writes/devices/Hall%20A/recording/start"
    key = s.seen[0].headers["Idempotency-Key"]
    assert s.seen[1].headers["Idempotency-Key"] == key == sub.idempotency_key
    assert sub.ids == ["w-1"]


def test_an_unknown_metadata_name_is_the_servers_refusal() -> None:
    s = Script((400, {"error": "no metadata register named 'TITEL'", "code": "bad_instruction"}))
    with pytest.raises(sdk.BadRequest) as err:
        client(s).device("Hall A").set_metadata("titel", "Wk 4")  # type: ignore[arg-type]
    assert err.value.code == "bad_instruction"
    assert [(r.method, r.url.raw_path) for r in s.seen] == [
        ("PUT", b"/v1/writes/devices/Hall%20A/metadata/titel")
    ], "one PUT, no catalog fetch and no retry"


def test_a_500_is_not_retried_and_a_given_key_is_sent() -> None:
    s = Script((500, {"error": "store down", "code": "internal"}))
    with pytest.raises(sdk.ServerError) as err:
        client(s).group("room 5").set_metadata("title", "Wk 4", key="k-7")
    assert len(s.seen) == 1, "one PUT and no retry"
    put = s.seen[0]
    assert put.method == "PUT"
    assert put.url.raw_path == b"/v1/writes/groups/room%205/metadata/title"
    assert put.headers["Idempotency-Key"] == "k-7"
    assert json.loads(put.content) == {"value": "Wk 4"}
    assert err.value.code == "internal"


def test_a_refusal_keeps_its_rejection() -> None:
    s = Script(
        (
            409,
            {
                "error": "Hall A is recording",
                "code": "conflict",
                "rejection": "metadata_frozen",
            },
        )
    )
    with pytest.raises(sdk.Conflict) as err:
        client(s).device("Hall A").set_metadata("title", "late")
    assert err.value.rejection == "metadata_frozen"
    assert err.value.message == "Hall A is recording"


def test_wait_follows_a_write_to_its_echo() -> None:
    s = Script((202, ACCEPTED), (200, record("pending")), (200, record("succeeded")))
    records = client(s).device("Hall A").start_recording().wait(timeout=5)
    assert records[0].status.state == "succeeded"
    assert s.seen[-1].url.path == "/v1/writes/w-1"


@pytest.mark.parametrize(
    ("state", "error"), [("failed", sdk.WriteFailed), ("canceled", sdk.WriteCanceled)]
)
def test_an_unsuccessful_write_raises_with_its_records(state: str, error: type) -> None:
    s = Script((202, ACCEPTED), (200, record(state)))
    with pytest.raises(error) as err:
        client(s).device("Hall A").reboot().wait()
    assert "device said E12" in str(err.value)
    assert len(err.value.records) == 1


def test_a_wait_that_runs_out_names_the_open_writes() -> None:
    s = Script((202, ACCEPTED), *[(200, record("in_flight"))] * 20)
    with pytest.raises(sdk.WaitTimeout) as err:
        client(s).device("Hall A").stop_recording().wait(timeout=0.01)
    assert "w-1" in str(err.value)


def test_target_asks_devices_then_groups() -> None:
    s = Script(
        (404, {"error": "no", "code": "unknown_device"}),
        (200, {"id": "room-5", "members": ["a"], "barrier_timeout_secs": 15, "barrier": "fail_batch"}),
    )
    target = client(s).target("room-5")
    assert isinstance(target, sdk.Group)
    assert [r.url.path for r in s.seen] == ["/v1/inventory/devices/room-5", "/v1/inventory/groups/room-5"]


def test_reads_decode_into_models() -> None:
    s = Script(
        (
            200,
            {
                "device": "Hall A",
                "field": "RUNNING_STATE",
                "value": {"type": "state", "value": "started"},
                "at": "2026-12-15T09:00:00.000Z",
            },
        )
    )
    read = client(s).device("Hall A").field("running_state", where="RUNNING_STATE:started")
    assert read.value.value == "started"
    assert s.seen[0].url.params["where"] == "RUNNING_STATE:started"


def test_unreachable_after_every_try() -> None:
    def refuse(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("connection refused", request=request)

    with pytest.raises(sdk.Unreachable):
        client(refuse).health()


@pytest.mark.parametrize(
    ("host", "base"),
    [("http://h:1", "http://h:1"), ("h:1", "http://h:1"), ("unix:///run/s.sock", "http://localhost")],
)
def test_host_spellings(host: str, base: str) -> None:
    from sismatic.client._transport import parse_host

    assert parse_host(host)[0] == base


@pytest.mark.parametrize("host", ["https://h:1", "unix://relative.sock", "http://h:1/v1", ""])
def test_host_refusals(host: str) -> None:
    from sismatic.client._transport import parse_host

    with pytest.raises(ValueError):
        parse_host(host)


def test_the_package_depends_on_nothing_that_reaches_a_device() -> None:
    import ast
    import pathlib

    src = pathlib.Path(sdk.__file__).parent
    for file in src.glob("*.py"):
        tree = ast.parse(file.read_text())
        for node in ast.walk(tree):
            names = []
            if isinstance(node, ast.Import):
                names = [a.name for a in node.names]
            elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
                names = [node.module]
            for name in names:
                top = name.split(".")[0]
                assert top != "sismatic", f"{file.name} imports the device facade"
                assert top in {
                    "__future__", "collections", "dataclasses", "importlib", "time", "typing",
                    "urllib", "uuid", "httpx", "pydantic",
                }, f"{file.name} imports {name}"
