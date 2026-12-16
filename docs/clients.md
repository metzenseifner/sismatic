# Clients

Which tool drives the recorders depends on whether a `sismatic-server` is in
between.

| Tool | Kind | Reaches recorders | Use it for |
|------|------|-------------------|------------|
| `sisctl` | Rust command line | through `sismatic-server`'s HTTP API, over TCP or a Unix socket | operating a fleet: scripts, cron jobs, people at a terminal |
| `sisctl mcp` | MCP server over stdio | the same, as `sisctl` | an agent, with destructive tools hidden unless allowed |
| `sismatic-sdk` | Python package | the same, over HTTP | Python services and notebooks against a running server |
| `sislab` | Rust command line | directly, over SSH | a lab bench with no server |
| `sismatic` | Python package (compiled) | directly, over SSH | lab scripts with no server |

The first three share every guarantee the server gives: one owner per device,
group commands whose members act together, refusals while a recording is in
progress, and writes that are recorded before any device is contacted. They
cannot do anything else: `sisctl` and its library `sismatic-client` may depend
on the wire contract and nothing behind it, which the workspace's dependency
check enforces, and `sismatic-sdk` depends on `httpx` and `pydantic` alone.

The last two bypass all of that on purpose. Two of them pointed at the same
recorder will each open their own SSH session, and neither knows what the other
is doing, which is the reason the server exists.

## Writes, the same way in every client

A write is accepted before it is performed: the server answers `202` with the
ids of the writes it queued. Every client then follows the writes to their
outcome unless asked not to (`sisctl -d`, or not calling `Submission.wait()`),
and keeps three outcomes apart:

| Outcome | `sisctl` exit | `sismatic-sdk` |
|---------|---------------|----------------|
| succeeded | 0 | `wait()` returns the records, each with the device's echo |
| failed | 6 | `WriteFailed` |
| canceled, because the device left the fleet | 7 | `WriteCanceled` |
| still queued when the wait ran out | 8 | `WaitTimeout` |

Every write is sent with an `Idempotency-Key`, and every retry reuses it, so a
retried start cannot start a second recording. A metadata or setting name the
server's catalog does not list is refused by the server with a `400`, and
nothing is queued.

## sismatic-sdk reference

::: sismatic_sdk.client
    options:
      members:
        - Client
        - Device
        - Group
        - Submission

::: sismatic_sdk.errors
