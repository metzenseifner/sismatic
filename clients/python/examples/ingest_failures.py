#!/usr/bin/env python3
"""Report failed ingest attempts across the fleet, from RECORDING_EVENTS.

One paged fleet query does the work. The server's `filter` trims each device's
event list to the failed events, so only failures cross the wire. Devices with
no RECORDING_EVENTS read are listed separately, because their failures are
invisible rather than absent.

    ingest_failures.py --host unix:///run/sismatic/sismatic.sock
    ingest_failures.py --group Halls --format csv > failures.csv
    ingest_failures.py --states archive_failed --since 2026-12-01

Exit status: 0 if no failures were found, 1 if any were, 2 on usage or
connection errors. So it can gate a cron job or a CI step.
"""

from __future__ import annotations

import argparse
import csv
import json
import os
import sys
from collections import Counter
from dataclasses import asdict, dataclass
from datetime import datetime, timezone

from sismatic.client import Client, SismaticError

# What counts as a failed ingest. These are the device's schedule states, as
# the server names them in RECORDING_EVENTS.state:
#   archive_failed    upload to the server failed (the device retries it)
#   archive_nomethod  no transfer method is configured, so nothing uploads
#   record_failed     the recording itself failed (package corrupted)
#   record_skipped    the transfer was skipped
DEFAULT_STATES = ("archive_failed", "archive_nomethod", "record_failed", "record_skipped")


@dataclass
class Failure:
    device: str
    state: str
    db_id: int
    start: str
    title: str
    identifier: str
    creator: str
    observed_at: str  # when the server last read this device's event table


def state_name(state: object) -> str:
    """A listed state is its name; an undocumented code arrives as a RootModel."""
    return str(getattr(state, "root", state))


def started(epoch: int | None) -> str:
    if epoch is None:
        return ""
    return datetime.fromtimestamp(epoch, timezone.utc).strftime("%Y-%m-%d %H:%M UTC")


def collect(
    client: Client, states: list[str], group: str | None, since: int | None
) -> tuple[list[Failure], list[str]]:
    failures: list[Failure] = []
    silent: list[str] = []
    after: str | None = None
    while True:
        page = client.fleet.devices(
            fields=["RECORDING_EVENTS"],
            group=group,
            filter="RECORDING_EVENTS.state:" + "|".join(states),
            after=after,
        )
        for row in page.devices:
            read = next((r for r in row.latest if r.field == "RECORDING_EVENTS"), None)
            if read is None:
                silent.append(row.device)
                continue
            # Match the variant by its wire tag, not by its generated class name
            # (ReadValueN), which is numbered and shifts when a variant is added.
            # mypy narrows the union from the tag, so no cast is needed.
            if read.value.type != "recording_events":
                continue
            for event in read.value.value:
                if since is not None and (event.start is None or event.start < since):
                    continue
                failures.append(
                    Failure(
                        device=row.device,
                        state=state_name(event.state),
                        db_id=event.db_id,
                        start=started(event.start),
                        title=event.title or "",
                        identifier=event.identifier or "",
                        creator=event.creator or "",
                        observed_at=read.at.strftime("%Y-%m-%d %H:%M:%S UTC"),
                    )
                )
        after = page.next
        if after is None:
            return failures, silent


def print_text(failures: list[Failure], silent: list[str], states: list[str]) -> None:
    by_device: dict[str, list[Failure]] = {}
    for f in failures:
        by_device.setdefault(f.device, []).append(f)

    print(f"Failed ingest report ({', '.join(states)})")
    print(f"{len(failures)} failure(s) on {len(by_device)} device(s)\n")
    for device, rows in sorted(by_device.items()):
        print(f"{device}  (events read {rows[0].observed_at})")
        for f in sorted(rows, key=lambda f: f.start):
            title = f.title or "(untitled)"
            print(f"  {f.start:<20} {f.state:<17} #{f.db_id:<5} {title}  {f.identifier}")
        print()

    if failures:
        print("By state:")
        for state, n in Counter(f.state for f in failures).most_common():
            print(f"  {state:<17} {n}")
        print()
    if silent:
        print("Not reporting RECORDING_EVENTS (their failures cannot be seen):")
        for device in sorted(silent):
            print(f"  {device}")


def day(text: str) -> int:
    """A YYYY-MM-DD date as epoch seconds at its start, UTC, the unit `start` uses."""
    try:
        return int(datetime.strptime(text, "%Y-%m-%d").replace(tzinfo=timezone.utc).timestamp())
    except ValueError:
        raise argparse.ArgumentTypeError(f"not a YYYY-MM-DD date: {text!r}") from None


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--host", default=os.environ.get("SISMATIC_HOST", "http://127.0.0.1:8080"))
    parser.add_argument("--group", help="only this group's members")
    parser.add_argument("--states", default=",".join(DEFAULT_STATES),
                        help="comma-separated states that count as failures")
    parser.add_argument("--since", type=day, help="only events that started on or after this date (YYYY-MM-DD)")
    parser.add_argument("--format", choices=["text", "csv", "json"], default="text")
    args = parser.parse_args()

    states = [s.strip() for s in args.states.split(",") if s.strip()]
    since: int | None = args.since

    try:
        with Client(args.host) as client:
            failures, silent = collect(client, states, args.group, since)
    except SismaticError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2

    if args.format == "json":
        json.dump({"failures": [asdict(f) for f in failures], "not_reporting": silent},
                  sys.stdout, indent=2)
        print()
    elif args.format == "csv":
        writer = csv.DictWriter(sys.stdout, fieldnames=list(Failure.__dataclass_fields__))
        writer.writeheader()
        writer.writerows(asdict(f) for f in failures)
    else:
        print_text(failures, silent, states)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
