# sismatic-sdk

A Python client of [sismatic-server](https://github.com/metzenseifner/sismatic)'s
HTTP API. It talks to a running server, over TCP or a Unix socket, and that is
the only way it reaches a recorder: reads come from the server's store, and
writes are queued by the server and performed by its intent relay. Everything
the server guarantees (one owner per device, group writes that start together,
refusals while a recording is in progress) therefore applies to every call.

For driving recorders directly on a lab bench, without a server, use the
[`sismatic`](https://pypi.org/project/sismatic/) package instead.

## Install

```console
pip install sismatic-sdk
```

Python 3.10 or newer. The only dependencies are `httpx` and `pydantic`.

## Quickstart

```py
from sismatic_sdk import Client

with Client("unix:///run/sismatic/sismatic.sock") as c:   # or "http://10.0.0.5:8080"
    read = c.device("atrium-101").field("firmware")
    print(read.value, "as of", read.at)

    room = c.group("room-5")
    room.set_metadata("title", "Week 4 — Lecture").wait()
    records = room.start_recording().wait(timeout=30)
```

## Reads come from the store

A read is what the server last polled, with the time it was taken in `at`. No
call waits on a device.

## Writes are queued, then followed

A write returns a `Submission` as soon as the server accepts it (`202`).
`Submission.wait()` follows each write to its outcome and returns the records,
each with the device's echo, or raises:

| exception       | meaning                                                         |
|-----------------|-----------------------------------------------------------------|
| `WriteFailed`   | the device would not take the write; `records` says which member |
| `WriteCanceled` | the device left the fleet before the write was sent             |
| `WaitTimeout`   | still queued when the wait ran out; follow it with `c.wait(ids)` |

Every write is sent with an `Idempotency-Key`, and retries reuse it, so a
retried `start_recording()` can never start a second recording. Pass
`key="..."` to make a retry from another process safe too.

## Errors

Refusals raise an `ApiError` subclass chosen by the server's error code:
`NotFound`, `BadRequest`, `Conflict` (with `rejection`, e.g.
`"metadata_frozen"`), `DeviceError` and `ServerError`. A server that cannot be
reached raises `Unreachable`.

## Field names

`ReadField`, `MetadataField` and `SettingField` are `Literal` types generated
from the server this package was released with, so a misspelled field is a
type error in mypy or pyright. The server still checks every name at run time.

## Examples

[`examples/ingest_failures.py`](examples/ingest_failures.py) reports failed
ingest attempts across the fleet from each recorder's `RECORDING_EVENTS`: which
events, on which devices, as text, CSV or JSON. The server's `filter` keeps only
the failed events, so it is one paged query however large the fleet. Devices
that report no event table are listed separately, since their failures cannot
be seen. It exits 1 when it finds a failure, so it can run from cron. The
server must have `RECORDING_EVENTS` in its sync schedule.

```sh
python examples/ingest_failures.py --host unix:///run/sismatic/sismatic.sock
python examples/ingest_failures.py --group Halls --since 2026-12-01 --format csv
```

The examples are type-checked with the package and have unit tests, so they
keep working as the SDK changes.

## License

ECL-2.0. Part of the [sismatic](https://github.com/metzenseifner/sismatic)
workspace.
