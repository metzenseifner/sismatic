"""The client against a running server (the flake's clients-e2e check).

Selected with `-m live`; `SISMATIC_E2E_HOST` names the server, and
`SISMATIC_E2E_OPS` the output of `sisctl catalog ops -o json`.
"""

from __future__ import annotations

import json
import os

import pytest

from sismatic import client as sdk
from sismatic.client import Client

pytestmark = pytest.mark.live


@pytest.fixture
def c() -> Client:
    host = os.environ.get("SISMATIC_E2E_HOST")
    if not host:
        pytest.skip("SISMATIC_E2E_HOST is not set")
    with Client(host) as client:
        yield client


def test_every_sisctl_operation_has_an_sdk_counterpart() -> None:
    ops = json.load(open(os.environ["SISMATIC_E2E_OPS"]))["operations"]
    names = {op["name"] for op in ops}
    assert names == set(sdk.OPERATIONS), (names ^ set(sdk.OPERATIONS))


def test_version_matches_the_server(c: Client) -> None:
    assert c.server_version() == sdk.__version__


def test_reads_and_inventory(c: Client) -> None:
    ids = [d.id for d in c.inventory.devices().devices]
    assert ids == ["Hall A", "Hall B"]
    assert isinstance(c.target("Halls"), sdk.Group)
    read = c.device("Hall A").field("running_state")
    assert read.device == "Hall A"
    group = c.group("Halls").field("RUNNING_STATE")
    assert [m.device for m in group.members] == ["Hall A", "Hall B"]


def test_a_group_recording_round_trip(c: Client) -> None:
    room = c.group("Halls")
    room.set_metadata("title", "from python").wait(timeout=20)
    started = room.start_recording()
    assert started.batch, "a group start is admitted as one batch"
    started.wait(timeout=20)
    with pytest.raises(sdk.Conflict) as err:
        c.device("Hall A").set_metadata("title", "too late")
    assert err.value.rejection == "metadata_frozen"
    room.stop_recording().wait(timeout=20)


def test_unknown_names(c: Client) -> None:
    # A read of a field the server never stored is a 404, and touches nothing.
    with pytest.raises(sdk.NotFound):
        c.device("Hall A").field("NO_SUCH_FIELD")  # type: ignore[arg-type]
    # A write to a name the server does not know is refused before it is queued.
    before = len(c.device("Hall A").writes().writes)
    with pytest.raises(sdk.BadRequest):
        c.device("Hall A").set_metadata("NO_SUCH_FIELD", "x")  # type: ignore[arg-type]
    assert len(c.device("Hall A").writes().writes) == before
