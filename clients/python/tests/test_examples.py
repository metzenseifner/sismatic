"""The examples against a scripted server, so they keep working as the SDK changes."""

from __future__ import annotations

import importlib.util
import sys
from pathlib import Path
from types import ModuleType

import httpx

from sismatic.client import Client

EXAMPLES = Path(__file__).resolve().parent.parent / "examples"


def load(name: str) -> ModuleType:
    spec = importlib.util.spec_from_file_location(name, EXAMPLES / f"{name}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module  # dataclasses look their module up here
    spec.loader.exec_module(module)
    return module


def event(db_id: int, state: object, start: int) -> dict[str, object]:
    return {"db_id": db_id, "state": state, "start": start, "title": f"Lecture {db_id}"}


def events_read(device: str, events: list[dict[str, object]]) -> dict[str, object]:
    return {
        "device": device,
        "field": "RECORDING_EVENTS",
        "value": {"type": "recording_events", "value": events},
        "at": "2026-12-16T11:00:00Z",
    }


def test_ingest_failures_pages_the_fleet_and_lists_silent_devices() -> None:
    pages = [
        {
            "devices": [
                # Already trimmed to failures by the server's filter; one has an
                # undocumented state code, which arrives as a bare integer.
                {"device": "Hall A", "latest": [events_read("Hall A", [
                    event(2, "archive_failed", 1765276200),
                    event(7, 42, 1765449000),
                ])]},
                {"device": "Hall B", "latest": [events_read("Hall B", [])]},
            ],
            "next": "Hall B",
        },
        {"devices": [{"device": "Hall C", "latest": []}], "next": None},
    ]
    seen: list[httpx.Request] = []

    def answer(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json=pages[len(seen) - 1])

    script = load("ingest_failures")
    client = Client("http://sis.test:8080", transport=httpx.MockTransport(answer), backoff=0)
    failures, silent = script.collect(client, ["archive_failed", "record_failed"], "Halls", None)

    assert [(f.device, f.state, f.db_id) for f in failures] == [
        ("Hall A", "archive_failed", 2),
        ("Hall A", "42", 7),
    ]
    assert silent == ["Hall C"]
    first = seen[0].url.params
    assert first["filter"] == "RECORDING_EVENTS.state:archive_failed|record_failed"
    assert first["fields"] == "RECORDING_EVENTS"
    assert first["group"] == "Halls"
    assert seen[1].url.params["after"] == "Hall B"


def test_ingest_failures_since_drops_earlier_events() -> None:
    page = {"devices": [{"device": "Hall A", "latest": [events_read("Hall A", [
        event(1, "archive_failed", 1765276200),  # 2025-12-09
        event(2, "archive_failed", 1765449000),  # 2025-12-11
    ])]}], "next": None}
    script = load("ingest_failures")
    client = Client(
        "http://sis.test:8080",
        transport=httpx.MockTransport(lambda _: httpx.Response(200, json=page)),
        backoff=0,
    )
    failures, _ = script.collect(client, ["archive_failed"], None, script.day("2025-12-10"))
    assert [f.db_id for f in failures] == [2]
