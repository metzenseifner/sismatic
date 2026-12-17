<div align="center">

# sismatic

**A polling server, HTTP API, CLI, and Python SDK for [Extron](https://www.extron.com/) devices speaking the Simple Instruction Set (SIS) over SSH.**

[![Build & Release](https://github.com/metzenseifner/sismatic/actions/workflows/pipeline.yml/badge.svg)](https://github.com/metzenseifner/sismatic/actions/workflows/pipeline.yml)
[![License: ECL-2.0](https://img.shields.io/badge/license-ECL--2.0-blue.svg)](./LICENSE)
[![Rust 1.96](https://img.shields.io/badge/rust-1.96.0-orange.svg)](./rust-toolchain.toml)
[![PyPI](https://img.shields.io/pypi/v/sismatic.svg)](https://pypi.org/project/sismatic/)
[![Ask DeepWiki](https://deepwiki.com/badge.svg)](https://deepwiki.com/metzenseifner/sismatic)

</div>

`sismatic` is **SIS + automatic**: it handles the SIS machinery — connection pooling,
the SSH handshake, byte-level framing, reconnection — behind the scenes, so you
address a fleet of recorders by id and send plain instructions.

The primary way to run it is **[`sismatic-server`](#sismatic-server)**: a single static
binary that keeps warm SSH connections to every device, polls the fields you care
about on the schedule you set, stores what it reads, and serves the result over a
JSON HTTP API. Your dashboard talks to the server; the server talks to the devices.

```console
$ sismatic-server -c configuration.yaml
$ curl localhost:8080/v1/reads/devices/atrium-101/fields/RUNNING_STATE
{"device":"atrium-101","field":"RUNNING_STATE","value":{"type":"state","value":"started"},"at":"2026-09-17T09:14:03Z"}
```

![Fleet Overview](docs/fleet_overview.png)

---

## Table of contents

- [Why sismatic?](#why-sismatic)
- [sismatic-server](#sismatic-server)
  - [Quickstart](#quickstart)
  - [Installation](#installation)
  - [Container image](#container-image)
- [Configuration](#configuration)
  - [Two documents, one process](#two-documents-one-process)
  - [Server configuration](#server-configuration)
  - [Inventory](#inventory)
  - [Environment variables](#environment-variables)
  - [Precedence](#precedence)
  - [Changing configuration while it runs](#changing-configuration-while-it-runs)
- [Observability](#observability)
  - [Fleet Overview](#fleet-overview)
  - [Telemetry](#http-api)
- [HTTP API](#http-api)
- [Concepts](#concepts)
  - [Warm versus cold connections](#warm-versus-cold-connections)
  - [Device groups](#device-groups)
  - [Field vetoes](#field-vetoes)
  - [Retention and the memory budget](#retention-and-the-memory-budget)
- [Clients](#clients)
  - [sisctl](#sisctl)
  - [sisctl mcp](#sisctl-mcp)
  - [Python: sismatic.client](#python-sismaticclient)
- [Direct use without a server](#direct-use-without-a-server)
- [Architecture](#architecture)
- [Development](#development)
  - [The simulated device](#the-simulated-device)
- [Documentation](#documentation)
- [License](#license)

## Why sismatic?

1. **A stable target.** SIS is a fixed, documented, unchanging protocol — the
   integration does not rot underneath you.
2. **Connections are somebody else's problem.** SSH handshakes to an SMP are
   expensive and its idle timer will drop you. `sismatic` keeps connections warm,
   re-dials what has gone cold, and shields a dead device from costing every
   caller a full timeout.
3. **No byte-level work.** Instructions and replies are typed values, not escape
   sequences.
4. **Devices are protected from your dashboard.** Reads are served from a store the
   poll loops populate, so an HTTP flood hits memory rather than a recorder.
5. **Reconfigurable in place.** Most settings — poll intervals, retention, the
   fleet itself — change over the API without a restart, which is what makes it
   deployable behind a ConfigMap.

## sismatic-server

The server starts three things on one Tokio runtime: a **sync** task set that
queries devices on a schedule, an **intent relay** that drains queued writes to
devices, and an **HTTP API** that serves what has been read.

```
                   ┌──────────────┐  poll    ┌─────────────┐
   HTTP clients ──▶│ sismatic-    │◀────────▶│  Extron SMP │
   (dashboards,    │   server     │  writes  │  devices    │
    scripts, k8s)  └──────┬───────┘          └─────────────┘
                          │ reads
                   ┌──────▼───────┐
                   │ store        │  latest + bounded history
                   └──────────────┘
```

### Quickstart

**1. Describe your devices** — `inventory.yaml`:

```yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/metzenseifner/sismatic/main/crates/sismatic-core/schemas/inventory.v2.schema.json
sismatic:
  schema_version: 2
  defaults:
    username: admin
    password: extron
    eager: true            # open connections up front and hold them warm

  devices:
    - id: atrium-101
      host: 10.0.0.7
    - id: annex-far
      host: 10.0.0.8
      connect_secs: 10     # this one is far away; override just the timeout

  groups:
    - id: room-5
      devices: ["atrium-101", "annex-far"]

# Other sections belong to other tools sharing this inventory; sismatic skips them.
projectors:
  - name: room-5-beamer
    ip: 10.0.0.90
```

**2. Describe the process** — `configuration.yaml`:

```yaml
schema_version: 2             # the one required key

inventory:
  config_path: inventory.yaml   # relative to *this* file

sync:
  interval_secs: 30
  fields: ["*"]               # every field core can query

store:
  retain: 24h
  max_memory: 256MiB

http:
  host: 127.0.0.1
  port: 8080
```

**3. Run it:**

```console
$ sismatic-server -c configuration.yaml
```

or in an OCI container (`docker run --rm $IMAGE --env-schema` to list all
environment variables):

```sh
DOCKER="${CONTAINER_RUNTIME:-$(command -v podman >/dev/null 2>&1 && echo podman || echo docker)}"
IMAGE=ghcr.io/metzenseifner/sismatic:latest
# IMAGE=docker.io/metzenseifner/sismatic:latest
# IMAGE=quay.io/metzenseifner/sismatic:latest

"$DOCKER" run --rm -p 127.0.0.1:8080:8080 \
  -e SISMATIC_SERVER__HTTP__HOST=0.0.0.0 \
  -v "$(pwd)/configuration.yaml:/etc/sismatic/configuration.yaml:ro,Z" \
  -v "$(pwd)/inventory.yaml:/etc/sismatic/inventory.yaml:ro,Z" \
  "$IMAGE"
```

Because the image already reads `/etc/sismatic/configuration.yaml` and the
referenced `inventory.config_path: inventory.yaml` therein, the parameters `-c` or
`-i` are optional. When binding to the loopback address `127.0.0.1`, you must
override it as `0.0.0.0` to avoid binding to the container's own loopback
address which a published container port cannot reach.
See [Container image](#container-image) for
replacing the config, and for keeping fleet edits across restarts.

or

```
$ nix develop
$ pushd crates/sismatic-http-api/http-ui && pnpm build && popd
$ cargo run --bin sismatic-server --features=ui -- -c crates/sismatic-server/tests/fixtures/configuration-all-fields.yaml
```

**4. Use it:**

```console
$ curl localhost:8080/health_check

# read one field of one device, as of the last poll
$ curl localhost:8080/v1/reads/devices/atrium-101/fields/RUNNING_STATE

# that field over time
$ curl 'localhost:8080/v1/reads/devices/atrium-101/fields/RUNNING_STATE/history?limit=50'

# start every recorder in room 5, together
$ curl -X POST localhost:8080/v1/writes/groups/room-5/recording/start
```

Or with [`sisctl`](#sisctl), which waits for the recorders' answers and turns
refusals into exit codes:

```console
$ sisctl read get atrium-101 RUNNING_STATE
$ sisctl record start room-5
```

Then open <http://localhost:8080/api> for the full interactive API reference.

### Installation

#### Prebuilt binaries

Every tagged release attaches a prebuilt `sismatic-server` for four targets, each
with a `.sha256` beside it. The tarball also holds the command lines: `sisctl`,
and `sisctl-direct`, which `sisctl direct` runs.

| Target                       | Runs on                              |
| ---------------------------- | ------------------------------------ |
| `x86_64-unknown-linux-musl`  | any x86_64 Linux — statically linked  |
| `aarch64-unknown-linux-musl` | any arm64 Linux — statically linked   |
| `x86_64-apple-darwin`        | Intel macOS                          |
| `aarch64-apple-darwin`       | Apple-silicon macOS                  |

The Linux builds are static, so there is no glibc floor and no runtime dependency
to install. The macOS builds link only against system libraries.

```console
$ tar -xzf sismatic-server-<version>-<target>.tar.gz
$ ./sismatic-server-<version>-<target>/sismatic-server --help
```

#### Container image

Every tagged release publishes a multi-arch image (`linux/amd64` and
`linux/arm64`) to three registries, identical on each:

```console
$ docker run --rm -p 8080:8080 ghcr.io/metzenseifner/sismatic:latest
$ docker run --rm -p 8080:8080 quay.io/metzenseifner/sismatic:latest
$ docker run --rm -p 8080:8080 docker.io/metzenseifner/sismatic:latest
```

That runs with nothing mounted: The image carries an empty fleet by default, so
the server comes up healthy on `0.0.0.0:8080` with `GET /health_check` answering
and `GET /v1/inventory/devices` answering `[]`. Give it a real fleet by mounting
a file over `/etc/sismatic/inventory.yaml`, or by posting to `/v1/inventory`.

There is no base image and no Dockerfile. The content is the same statically
linked musl binary as the one within the tarball. The only additional files are
two config files and an `/etc/passwd` — no shell, no package manager, no CA
bundle. It runs as uid `65532` and needs no writable filesystem.

It is possible to configure the server with environment variables and only mount
the inventory file. Easily list supported environment variable with
`docker run --rm ghcr.io/metzenseifner/sismatic:latest --env-schema` (`sismatic-server --env-schema`).


```console
$ docker run --rm -p 8080:8080 \
    -e SISMATIC_SERVER__STORE__RETAIN=7d \
    -e SISMATIC_SERVER__SYNC__INTERVAL_SECS=60 \
    -v ./inventory.yaml:/etc/sismatic/inventory.yaml:ro \
    ghcr.io/metzenseifner/sismatic:latest
```


**Replacing the server config.** To change more than a few keys, mount a
directory of your own over `/etc/sismatic`. The image reads
`/etc/sismatic/configuration.yaml` without being told, and a relative
`inventory.config_path` resolves against that file's directory, so the two
files travel together and no `-c` or `-i` is needed:

```text
my-sismatic/
├── configuration.yaml
└── inventory.yaml
```

```yaml
# my-sismatic/configuration.yaml
schema_version: 2
http:
  host: 0.0.0.0      # required in a container; see below
  port: 8080
inventory:
  config_path: inventory.yaml
sync:
  interval_secs: 300
  fields: ["*"]
```

```console
$ docker run --rm -p 127.0.0.1:8080:8080 \
    -v "$(pwd)/my-sismatic:/etc/sismatic:ro,Z" \
    ghcr.io/metzenseifner/sismatic:latest
```

Furthermore, you can configure the container by mounting a directory rather than
each file separately. This avoids the problem that a bind-mounted file cannot be
changed at runtime. By bind-mounting the directory, a `POST /v1/config/reload`
would read files changed on the host system unlike whereas a bind-mounted file
would only reflect the state of the file at the time the mount was created.

an editor that saves by replacing the file leaves a
single-file bind mount pointing at the old copy, so [`POST
/v1/config/reload`](#changing-configuration-while-it-runs) would keep reading
what you meant to change. The environment still wins over the mounted file, as
above.
[`server_configuration.yaml`](crates/sismatic-server/server_configuration.yaml)
is the fully commented starting point; it binds `127.0.0.1`, which is right for
the binary on a host and must become `0.0.0.0` in a container.

Note about `0.0.0.0` security: It is only safe within a container. The
container's network namespace is a boundary: the port is reachable from wherever
`-p` publishes it, and nowhere else. A bare `-p 8080:8080` publishes on every
interface of the host, and the API has no authentication — anyone who reaches it
can start recordings, change the config, and export the fleet with its device
passwords
(`GET /v1/inventory/config/export?include_secrets=true`). This is why the
default configuration binds to `127.0.0.1`.

**Persisting mutable fleet changes across restarts.** Devices added or changed through
`/v1/inventory` live in the process and are gone at the next start, unless
[`inventory.runtime_config_path`](#inventory) names a file to persist them to.
That file makes sense on 

- A writable volume that outlives the
container.
- It must be an absolute path, since a relative one would
resolve from the read-only path, `/etc/sismatic`.

```yaml
# my-sismatic/configuration.yaml
schema_version: 2
inventory:
  config_path: inventory.yaml
  runtime_config_path: /var/lib/sismatic/inventory.state.yaml
```

The server runs as uid `65532`, and the image's `/var/lib/sismatic` is owned by
root, so the volume has to be made writable for that user. A fresh named volume
would copy the incorrect root ownership of the `/var/lib/sismatic` directory and
not work.

A host directory does:

```console
$ mkdir -p state

# Podman: `U` chowns the directory to the container's user
$ podman run --rm -p 127.0.0.1:8080:8080 \
    -v "$(pwd)/my-sismatic:/etc/sismatic:ro,Z" \
    -v "$(pwd)/state:/var/lib/sismatic:U,Z" \
    ghcr.io/metzenseifner/sismatic:latest

# Docker on Linux: hand the directory to uid 65532 first
$ sudo chown 65532:65532 state
$ docker run --rm -p 127.0.0.1:8080:8080 \
    -v "$(pwd)/my-sismatic:/etc/sismatic:ro,Z" \
    -v "$(pwd)/state:/var/lib/sismatic:Z" \
    ghcr.io/metzenseifner/sismatic:latest
```

If the ownership wrong it will fail quietly.
The server logs that the changes could not be persisted and will not survive a restart.
Note that the state file **wins at startup**, so
changes to the read-only inventory of devices will have no effect until `POST /v1/inventory/config/reset`
overrides the runtime config with data from the read-only inventory of devices
file. Remember that the runtime mutable state file also holds device
credentials, because it exists to be loadable, so protect `state/` like a
secret.

See [Deployment](docs/deployment.md) for Kubernetes manifests, which
`nix build .#k8s` generates for the version you are running.

#### Nix

The same artifact is one command away locally — CI runs exactly this, and nothing
about the build lives in the workflow:

```console
$ nix run   .#server -- --help    # run it straight out of the flake
$ nix build .#server-release      # -> result/sismatic-server-<version>-<target>.tar.gz
$ nix build .#container           # -> result, a docker-archive: docker load < result
$ nix build .#k8s                 # -> result/, example Kubernetes manifests
$ nix build .#env-reference       # -> result, every setting as a Markdown table
$ nix build .#container-docs  # -> result/, the page each registry shows
```

Each architecture is built on its own native runner, so `nix build .#server-release`
produces the artifact for the machine you run it on.

#### From source

```console
$ cargo build --release -p sismatic-server
```

#### Python

```console
$ pip install sismatic
```

Python 3.10+. One package with two halves: `sismatic.client`, pure Python, goes
through the server ([Clients](#python-sismaticclient)), and `sismatic.direct`, a
compiled driver installed where it is built, goes straight to the recorders
([Direct use without a server](#python-sismaticdirect)).

## Configuration

### Two documents, one process

| Document                      | Names it                    | Default               | Describes                                                     |
| ----------------------------- | --------------------------- | --------------------- | ------------------------------------------------------------- |
| **Server configuration**      | `-c` / `SISMATIC_SERVER__CONFIG` | `configuration.yaml` | The process: what to poll, what to keep, where to listen      |
| **Inventory**                 | `inventory.config_path`     | `inventory.toml`        | The fleet (`sismatic` section): hosts, credentials, timeouts, groups |

They are deliberately separate. The inventory is passed to `sismatic-core`
as-is and could be shared with another process (the CLI and the Python SDK read
exactly this file); the server document is about one running server.

**Both documents can be written in YAML or TOML**, and the format is inferred from
the file extension — so `configuration.yaml` and `configuration.toml` are equally
valid, as are `inventory.yaml` and `inventory.toml`. Mixing is fine: a YAML server
config may name a TOML inventory. The server configuration additionally accepts
JSON; the inventory, as the server reads it, is YAML or TOML only (a
`inventory.json` is refused with `unsupported config file extension`, though the CLI
and the Python SDK do accept it).

A relative `inventory.config_path` is resolved against the **server config file's
own directory**, not the process's working directory. (A path given on the command
line is relative to the working directory, as a command-line path should be.)

Every key in both documents is checked on load: an unknown or misspelled key is a
startup error naming the key, never a setting that silently did nothing.

### Server configuration

The document states `schema_version: 2` at the top level. That is the only
required key: every section, and every key inside one, is optional and falls
back to the built-in default in the tables below. A file without the key, or at
another version, is refused at startup with a message saying what to change.

<table>
<tr><th>YAML — <code>configuration.yaml</code></th><th>TOML — <code>configuration.toml</code></th></tr>
<tr valign="top"><td>

```yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/metzenseifner/sismatic/main/crates/sismatic-server/schemas/configuration.v2.schema.json
schema_version: 2

inventory:
  config_path: inventory.yaml
  # runtime_config_path: inventory.state.yaml

intent_relay:
  poll_ms: 250
  max_attempts: 3

sync:
  interval_secs: 300
  fields:
    - "*"
    - name: RUNNING_STATE
      interval_secs: 5
    - name: MAC_ADDRESS
      interval_secs: 0
    - name: RECORDING_EVENTS
      interval_secs: 900

store:
  retain: 24h
  cleanup_interval: 5min
  max_memory: 256MiB

http:
  host: 0.0.0.0
  port: 9000
```

</td><td>

```toml
#:schema https://raw.githubusercontent.com/metzenseifner/sismatic/main/crates/sismatic-server/schemas/configuration.v2.schema.json
schema_version = 2

[inventory]
config_path = "inventory.toml"
# runtime_config_path = "inventory.state.toml"

[intent_relay]
poll_ms = 250
max_attempts = 3

[sync]
interval_secs = 300
fields = [
  "*",
  { name = "RUNNING_STATE", interval_secs = 5 },
  { name = "MAC_ADDRESS", interval_secs = 0 },
  { name = "RECORDING_EVENTS", interval_secs = 900 },
]

[store]
retain = "24h"
cleanup_interval = "5min"
max_memory = "256MiB"

[http]
host = "0.0.0.0"
port = 9000
```

</td></tr>
</table>

Those are the same settings in each format, each naming the inventory in its own.
One YAML-only wrinkle is worth knowing: a bare `*` opens an alias in YAML, so the
wildcard **must be quoted** there. In TOML it is an ordinary string either way.

#### `inventory`

| Key                   | Default        | Meaning                                                                 |
| --------------------- | -------------- | ----------------------------------------------------------------------- |
| `config_path`         | `inventory.toml` | The inventory, relative to this file's directory.                |
| `runtime_config_path` | *unset*        | Where fleet edits made over the API are persisted. Unset means nothing is persisted, so the inventory stays unambiguously authoritative and a restart returns to exactly what it says. |

Set `runtime_config_path` only if you want a fleet edited through the API to
survive a restart, and know what that buys: the state file then **wins at startup**,
so an edit to `inventory.yaml` has no effect until a reset adopts it (the server warns
on every startup that loads from it, naming both paths), and it necessarily carries
device credentials, since it exists to be loadable.

#### `sync`

The polling runtime. `interval_secs` is the default cadence; `fields` says what to
poll and lets any field override it.

| Key             | Default | Meaning                                                     |
| --------------- | ------- | ----------------------------------------------------------- |
| `interval_secs` | `30`    | Default poll interval for every listed field.                |
| `fields`        | `["*"]` | Which fields to poll. Entries are a bare name or a `{ name, interval_secs }` pair. |

`"*"` is a catch-all standing for every field `sismatic-core` can query, so a
deployment never has to spell the catalog out. A named field outranks the wildcard,
which is what makes the idiom above work: everything at 300s, `RUNNING_STATE` at 5s,
and `MAC_ADDRESS` listed but never polled (`interval_secs: 0`) because it does not
change.

`RECORDING_EVENTS` is the one field worth a deliberate decision, because it is the
one whose reply is a *list*: the recorder answers its whole table, which on a unit
with a year of recordings is tens of kilobytes, and it changes only when a recording
starts or ends. The wildcard polls it at the default cadence like anything else, so
a deployment that never names it is re-reading that table every `interval_secs`.
How soon a new recording has to become visible is an operator's call rather than
something this crate can guess, which is why it ships as a lever and not a special
case: give it an interval of its own, or `0` to leave it in the file and never poll
it at all. Reads are served from the store, so `0` means the field has no value to
serve rather than one fetched on demand — the interval is also the staleness.

#### `store`

What the store keeps, and how much of the machine it may use. See
[Retention and the memory budget](#retention-and-the-memory-budget) for the reasoning.

| Key                 | Default   | Accepts                                                        |
| ------------------- | --------- | -------------------------------------------------------------- |
| `retain`            | `24h`     | A rolling window (`30d`, `2 weeks`, `1h 30min`), a fixed floor (`2026-01-01T00:00:00Z`, or a bare `2026-01-01` read as midnight UTC), or `forever`. |
| `cleanup_interval`  | `5min`    | A duration, or `never` / `0` to start no sweeper at all.       |
| `max_memory`        | `256MiB`  | `512MiB`, `2GB`, `1.5GiB`, a plain byte count, or `unlimited`.  |
| `cleanup_on_remove` | `false`   | Whether removing a device also drops its recorded reads.        |

Durations use [systemd's time-span spelling](https://www.freedesktop.org/software/systemd/man/systemd.time.html)
— terms of `<number><unit>`, summed, with `s`/`min`/`h`/`d`/`w`/`M`/`y` and their
long forms. Sizes follow `systemd`'s `MemoryMax=`: `KiB`/`MiB`/`GiB`/`TiB` and the
bare `K`/`M`/`G`/`T` are powers of 1024, while `KB`/`MB`/`GB`/`TB` are powers of 1000.
Every key here also accepts a plain integer — seconds for the durations, bytes for
the size — which is what makes the section reachable from the environment.

A bare `0` is rejected for `retain` rather than guessed at, because "off" and "keep
nothing" are opposite readings of it and only one of them is safe. Write `forever`.

#### `http`

| Key    | Default     | Meaning                     |
| ------ | ----------- | --------------------------- |
| `host` | `127.0.0.1` | Interface to bind.          |
| `port` | `8080`      | Port to bind.               |
| `socket` | unset     | A Unix socket to serve on **as well**, e.g. `/run/sismatic/sismatic.sock`. TCP stays bound for clients on other machines. Created with mode `0660`, so the socket's group decides who may connect; a stale socket left by a crash is cleared at startup, and anything else at that path is refused. |

#### `intent_relay`

How the write side drains its outbox.

| Key            | Default | Meaning                                                                        |
| -------------- | ------- | ------------------------------------------------------------------------------ |
| `poll_ms`      | `250`   | Floor on how long an accepted write waits before a device hears about it.       |
| `max_attempts` | `3`     | Total tries, not retries — `1` means a write that fails once is not re-attempted. |

#### `schema_version`

The layout of the document. `2` is the only version this build reads, and the
key cannot be set from the environment: the version describes the file.

The document has a JSON Schema, so an editor can check the file while you
write it. Point the file at it with a modeline, `# yaml-language-server:
$schema=<url>` in YAML or `#:schema <url>` in TOML, with `<url>` being
`https://raw.githubusercontent.com/metzenseifner/sismatic/main/crates/sismatic-server/schemas/configuration.v2.schema.json`.

Like the inventory's, the schema is generated from the Rust types the loader
reads with, and its descriptions are those types' doc comments, the same text
`--env-schema` prints. After changing a config type, regenerate it with
`nix run .#update-server-config-schema` (or, without Nix,
`UPDATE_SCHEMA=1 cargo test -p sismatic-server --lib published_schema`) and
commit the result; the test fails until the committed file matches.

**Migrating from the unversioned layout.** Before version 2 the document had no
`schema_version` and an optional `defaults` table that repeated four keys as
fallbacks. Add `schema_version: 2` and move each `defaults` key into its own
section:

| Was                       | Now                  |
| ------------------------- | -------------------- |
| `defaults.interval_secs`  | `sync.interval_secs` |
| `defaults.fields`         | `sync.fields`        |
| `defaults.host`           | `http.host`          |
| `defaults.port`           | `http.port`          |

If a section already set the key, the section's value was the one in force, and
the `defaults` entry can simply be deleted. The same goes for the environment:
`SISMATIC_SERVER__DEFAULTS__*` becomes `SISMATIC_SERVER__SYNC__*` or
`SISMATIC_SERVER__HTTP__*`. A `POST /v1/config/reload` that finds an old file on
disk answers `409` with `code: unsupported_schema_version` and keeps running
under the settings it had.

### Inventory

The fleet lives in an *inventory*: one file a site can share between every tool
that needs to know what equipment exists. Each tool owns one top-level section.
Sismatic's is `sismatic`, and sismatic reads nothing else: any other top-level
section (projectors, cameras, anything without SIS) is skipped unread, so its
contents cannot fail sismatic's load. Inside its own section sismatic is strict,
and an unknown key there is an error.

The section declares its own version, `schema_version: 2`, inside `sismatic:`.
The version belongs to the section, not the file: each tool sharing the
inventory versions its own section, so one tool's layout change never touches
another's. The version names the layout the rest of the section is read with,
and it is read first, wherever it is written in the section. A build reads every
layout it supports and writes the newest one, so a file from a newer sismatic is
refused as newer, not as malformed. Today 2 is the only layout. A file without a `sismatic` section or a section without
`schema_version`, including any devices file written before 2.0 with
`defaults`, `devices` and `groups` at the top level, is refused with directions
for migrating it. To migrate, move those three keys under `sismatic:` and add
`schema_version: 2` beside them. In TOML, that means a `[sismatic]` table with
`schema_version = 2`, then `[sismatic.defaults]`, `[[sismatic.devices]]` and
`[[sismatic.groups]]`.
The singular `device` and `group` spellings are no longer accepted.

The section holds an optional `defaults` table, the devices, and any groups over
them. Each device inherits every default it does not set itself, so a nearby
device can be three lines while a far one overrides only the timeouts it needs.

#### Schema

[`inventory.v2.schema.json`](crates/sismatic-core/schemas/inventory.v2.schema.json)
is a JSON Schema for the document. It covers the `sismatic` section, its
`schema_version` included, and leaves every other section open. Point an editor at it for
completion and validation:

- YAML (yaml-language-server): `# yaml-language-server: $schema=<url>` on the first line
- TOML (Taplo, Even Better TOML): `#:schema <url>` on the first line
- JSON: a top-level `"$schema": "<url>"` key, which sismatic skips like any other section

with `<url>` being `https://raw.githubusercontent.com/metzenseifner/sismatic/main/crates/sismatic-core/schemas/inventory.v2.schema.json`.
The version is in the file name, so a later layout gets a new file and an
inventory pinned to v2 keeps validating. `GET /v1/inventory/config/export` writes this
reference into every export.

The schema is JSON Schema 2020-12. It uses only constructs that draft-07
validators treat the same way, so editors that predate 2020-12 validate with it
too. It is generated from the Rust types the loader reads with, not written by
hand, so the two cannot disagree. After changing those types, regenerate it with
`nix run .#update-inventory-schema` (or, without Nix,
`UPDATE_SCHEMA=1 cargo test -p sismatic-core --lib published_schema`) and commit
the result; the test fails until the committed file matches. A layout's schema is frozen once it has
shipped: the test refuses to regenerate an older layout's file, and explains how
to keep that layout's types unchanged instead.

<table>
<tr><th>YAML — <code>inventory.yaml</code></th><th>TOML — <code>inventory.toml</code></th></tr>
<tr valign="top"><td>

```yaml
sismatic:
  schema_version: 2
  defaults:
    port: 22023
    username: admin
    password: extron
    connect_secs: 5
    exchange_secs: 3
    eager: true
    sis_keepalive_secs: 120
    eager_retry_secs: 30
    cold_backoff_secs: 30
    auto_disable_after: 2
    self_heal_secs: 0

  devices:
    - id: atrium-101
      host: 10.0.0.7

    - id: annex-far
      host: 10.9.40.12
      connect_secs: 20
      exchange_secs: 10
      # unlicensed on this unit; never ask
      disabled_fields:
        - STREAM_2_NAME
        - STREAM_3_NAME

  groups:
    - id: room-5
      devices: ["atrium-101", "annex-far"]
      barrier_timeout_secs: 15
      barrier: fail_batch
```

</td><td>

```toml
[sismatic]
schema_version = 2

[sismatic.defaults]
port = 22023
username = "admin"
password = "extron"
connect_secs = 5
exchange_secs = 3
eager = true
sis_keepalive_secs = 120
eager_retry_secs = 30
cold_backoff_secs = 30
auto_disable_after = 2
self_heal_secs = 0

[[sismatic.devices]]
id = "atrium-101"
host = "10.0.0.7"

[[sismatic.devices]]
id = "annex-far"
host = "10.9.40.12"
connect_secs = 20
exchange_secs = 10
# unlicensed on this unit; never ask
disabled_fields = ["STREAM_2_NAME", "STREAM_3_NAME"]

[[sismatic.groups]]
id = "room-5"
devices = ["atrium-101", "annex-far"]
barrier_timeout_secs = 15
barrier = "fail_batch"
```

</td></tr>
</table>

#### Device keys

`id` and `host` are the only keys a device must state itself. `username` and
`password` must be resolvable from the device or from `defaults`; everything else
falls back to a built-in default.

| Key                  | Default   | Meaning                                                                       |
| -------------------- | --------- | ----------------------------------------------------------------------------- |
| `id`                 | *required*| How every facade addresses this device. Shares a namespace with group ids.      |
| `host`               | *required*| Hostname or address.                                                          |
| `port`               | `22023`   | SSH port.                                                                     |
| `username`           | —         | SSH user. Required, from here or `defaults`.                                   |
| `password`           | —         | SSH password. Required, from here or `defaults`.                               |
| `connect_secs`       | `5`       | Connect (handshake) timeout.                                                  |
| `exchange_secs`      | `3`       | Per-instruction round-trip timeout.                                           |
| `eager`              | `false`   | Hold a warm connection rather than connecting on first instruction.            |
| `sis_keepalive_secs` | `120`     | While warm, how often to send a benign probe so the device's idle timer never fires. `0` disables. |
| `eager_retry_secs`   | `30`      | While eager but cold, how often to re-attempt the handshake. `0` gives up after the first failure. |
| `cold_backoff_secs`  | `30`      | After a failed dial, how long before another is attempted. `0` disables the gate. |
| `disabled_fields`    | *unset*   | Fields never to ask this device for. Inherited whole or not at all.            |
| `auto_disable_after` | `2`       | Consecutive refusals that take a field out of the schedule by themselves. `0` disables the inference. |
| `self_heal_secs`     | `0`       | How often to retry an auto-disabled field. `0` never retries.                  |

`disabled_fields` is the one key that does not merge: a device writing its own list
**replaces** the inherited one rather than adding to it. That is deliberate — it is
what lets one licensed unit opt out of a fleet-wide veto with `disabled_fields: []`.

#### Group keys

| Key                    | Default                                    | Meaning                                                    |
| ---------------------- | ------------------------------------------ | ---------------------------------------------------------- |
| `id`                   | *required*                                 | How the group is addressed.                                |
| `devices`              | *required*                                 | Member ids, each naming a device defined in the same file.  |
| `barrier_timeout_secs` | derived from the slowest member's connect + exchange | How long to hold a group command waiting for every member. |
| `barrier`              | `fail_batch`                               | `fail_batch` or `dispatch_ready` — what to do when the wait expires with members missing. |

Nothing under a group inherits from `defaults`: a group is a name over existing
devices plus a policy of its own, and a fleet-wide default barrier would be a claim
about groups this file cannot make.

### Environment variables

Every key of the server configuration is reachable from the environment. The
variable name is the prefix `SISMATIC_SERVER`, then the key path, joined by a double
underscore and upper-cased:

```sh
SISMATIC_SERVER__CONFIG=/etc/sismatic/configuration.yaml   # which file to read
SISMATIC_SERVER__INVENTORY__CONFIG_PATH=/etc/sismatic/inventory.yaml
SISMATIC_SERVER__SYNC__INTERVAL_SECS=60
SISMATIC_SERVER__SYNC__FIELDS=RUNNING_STATE,FIRMWARE        # lists are comma-separated
SISMATIC_SERVER__STORE__RETAIN=7d
SISMATIC_SERVER__STORE__CLEANUP_INTERVAL=10min
SISMATIC_SERVER__STORE__MAX_MEMORY=2GiB
SISMATIC_SERVER__HTTP__HOST=0.0.0.0
SISMATIC_SERVER__HTTP__PORT=8080
```

`SISMATIC_SERVER__CONFIG` is the one variable that is not a config key: it names
*which* document to load, so it must be answered before there is a document to look in.
The reverse also holds for one key: `schema_version` has no variable, because it
describes the file's layout and the environment has none.

The list above is a sample, not the surface. The surface is derived from the
config type itself, so the binary can print it:

```console
$ sismatic-server --env-schema
{
  "prefix": "SISMATIC_SERVER",
  "separator": "__",
  "list_separator": ",",
  "keys": [
    {
      "path": "store.retain",
      "var": "SISMATIC_SERVER__STORE__RETAIN",
      "types": ["string", "integer"],
      "list": false,
      "description": "a duration (30d, 2 weeks, 1h 30min), an instant ..."
    },
    ...
  ]
}
```

That document is where the reference table, the example `ConfigMap` and the
server's own list of comma-separated keys all come from — so adding a setting
to the config struct adds it everywhere at once, with no list to keep in step.
`nix build .#env-reference` renders it as a table.

### Precedence

Most specific wins, and every layer is optional. For the host and the port:

1. `--host` / `--port` on the command line
2. `SISMATIC_SERVER__HTTP__HOST` / `SISMATIC_SERVER__HTTP__PORT`
3. `http:` in the file
4. the built-in constant

Which file to read follows the same shape: `-c/--config-path`, then
`SISMATIC_SERVER__CONFIG`, then `configuration.yaml` in the working directory.

Flags carry no clap-side defaults, deliberately — a default supplied by the command
line would be indistinguishable from one you typed, and would outrank every layer
below it on every run.

```console
$ sismatic-server --help
  -c, --config-path <PATH>             Path to server configuration file
  -i, --inventory-config-path <PATH>   Path to devices configuration file
  -H, --host <HOST>                    Host to serve on
  -p, --port <PORT>                    Port to serve on
```

### Changing configuration while it runs

Most of the server document can be changed without restarting the process:

```text
GET   /v1/config          every setting as it stands
PATCH /v1/config          change some of them
POST  /v1/config/reload   read the config file again and apply it
```

A change takes effect before the response is written. Re-timing a field starts and
stops the poll loops for it; a new retention window is enforced at the next sweep,
and a lowered `max_memory` discards the oldest history immediately.

```sh
# poll everything every sixty seconds
curl -X PATCH localhost:8080/v1/config \
     -H 'content-type: application/json' \
     -d '{"sync": {"interval_secs": 60}}'

# watch one field closely and leave the rest alone
curl -X PATCH localhost:8080/v1/config \
     -H 'content-type: application/json' \
     -d '{"sync": {"fields": [{"name": "RUNNING_STATE", "interval_secs": 5},
                              {"name": "*", "interval_secs": 300}]}}'

# keep less, and cap the store harder
curl -X PATCH localhost:8080/v1/config \
     -H 'content-type: application/json' \
     -d '{"store": {"retain": "6h", "max_memory": "64MiB"}}'
```

The body speaks the same vocabulary as the config file — `30d`, `512MiB`, `never`,
`forever`, `unlimited`, `interval_secs: 0` for a field you want listed and not
polled — because it is parsed by the same code. A key you do not name is left alone,
and a misspelled key is a `400` rather than a setting that silently did nothing.

`GET /v1/config` returns a complete statement of every setting, and that body is
itself a valid `PATCH` body. So read-modify-write is safe to script: fetch it, change
one number, send it back, and nothing you did not touch moves.

**What cannot change.** `http` and both paths under `inventory` are reported and not
editable — one is the socket the server is already bound to, the others name the files
the device registry and its SSH sessions were built from. Naming any of them at the
value it already has is accepted (that is what keeps the whole document a valid
patch); changing one is a `409` saying a restart is what applies it.

Their *contents* are a different matter. `POST /v1/inventory/config/reset` re-reads
`inventory.config_path` and adopts it wholesale, and the `/v1/inventory` routes change
the fleet without touching any file — so a device no longer needs a restart to arrive.
Whether such a change outlives the process depends on `inventory.runtime_config_path`.

**A patch is not written to disk.** It changes the running process, and the file stays
the single source of truth — so a `PATCH` is an override that lasts until the next
reload or restart. Put a change you want to survive in the file.

#### Kubernetes

Keep the server config in a ConfigMap and mount it as the file the server reads.
kubelet rewrites that file within a minute or so of the ConfigMap changing, and
nothing tells the process — so a watcher calls the reload route:

```console
$ curl -X POST localhost:8080/v1/config/reload
```

That re-runs exactly the load the process ran at startup — file, then environment,
then the flags the command line carried — so the running settings converge on the
ConfigMap. It takes no body and is idempotent, which is what makes it safe to call on
every write to the mounted volume (a ConfigMap update produces more than one). Either
a sidecar watching the mount or a `kubectl exec` in a rollout hook will do.

| Status | Meaning                                                                                        |
| ------ | ---------------------------------------------------------------------------------------------- |
| `200`  | Applied. The body is every setting as it now stands.                                            |
| `400`  | The file parsed but a value could not be applied. Nothing was reloaded.                         |
| `409`  | `code: conflict`: `http` or an `inventory` path moved. Those need a restart, so nothing was reloaded — roll the deployment. |
| `409`  | `code: unsupported_schema_version`: the file states a `schema_version` this build does not read, or none. Nothing was reloaded — fix the file and reload again. |
| `500`  | The file could not be read or parsed. The server keeps running under the settings it had.       |

The `409 conflict` is the one worth automating around: it is the ConfigMap telling
you this particular change is a rolling restart rather than a reload. Tell the two
`409`s apart by `code`, not by the message.

> [!WARNING]
> There is no authentication in front of `/v1/config` yet, and unlike the rest of the
> API it changes what the server does. Keep it behind whatever fronts the service — a
> NetworkPolicy, an ingress rule, or by not exposing the port beyond the cluster.

## Observability

### Fleet Overview

An overview of your devices and groups provides a realtime dashboard of your
fleet. It is built into sismatic-server and reachable at the `/ui`. It has the
following features:

- Control how often to poll the store for keeping the UI in sync.
- Filters using fuzzy search across all groups and devices to find information
  faster.
- Ad-hoc control over the recording state for both device groups and devices.
- A **Controls** setting with three positions, of which *Read-only* is how the
  dashboard starts. Every control that can reach a device — Start, Stop, Pause,
  and the metadata registers — is turned off until it is set to *Unlocked*, so a
  page left open to watch a recording cannot stop it with a stray click while
  someone is opening folds to see what is going on. The bar is outlined in amber
  for as long as it is unlocked.
- *Hidden*, the third position, takes the recording buttons off the cards
  altogether rather than greying them out, and leaves the registers as values to
  read. For a dashboard on a foyer screen or in a room where nobody should be
  starting anything: there is nothing to click, so there is nothing to explain.
  The setting is remembered in that browser, and it is not a permission — the
  API is open to anything that can reach it either way.
- Details about each device can be hidden, shown, or pinned to the top of each
  visual card for tighter control over what gets shown.

### Telemetry

Data is retrieved from the devices at an interval you control. The data is
collected into a store whose lifecycle you also control. This data can be
retrieved by other monitoring processes and persisted elsewhere. See the [HTTP
API](#http-api) for respective endpoints.

## HTTP API

Interactive reference at **`/api`**, OpenAPI document at **`/api-docs/openapi.json`**.
A group id is accepted anywhere a device id is.

**Reads** — served from the store, so they never touch a device:

| Route                                                         | Returns                                     |
| ------------------------------------------------------------- | ------------------------------------------- |
| `GET /v1/reads`                                               | Which fields the routes below accept         |
| `GET /v1/reads/devices`                                       | The whole fleet's latest values, filtered and paged (`?fields=&devices=&group=&where=&limit=&after=`) |
| `GET /v1/reads/devices/{id}/fields`                           | One device's latest reads                    |
| `GET /v1/reads/devices/{id}/fields/{field}`                   | One field, as of the last poll               |
| `GET /v1/reads/devices/{id}/fields/{field}/history`            | One field over time (`?start=&end=&limit=`)  |
| `GET /v1/reads/groups`, `…/groups/{id}/fields[/{field}[/history]]` | The same four shapes, per group        |

**Writes** — recorded and answered `202 Accepted` with a `Location` header; the
intent relay contacts the device afterwards, and the `Location` route reports the
outcome:

| Route                                                  | Does                                            |
| ------------------------------------------------------ | ----------------------------------------------- |
| `GET  /v1/writes`                                      | Which names a write may address                  |
| `POST /v1/writes/devices/{id}/recording/start`         | Start recording (also `stop`, `pause`)           |
| `GET  /v1/writes/devices/{id}/recording`               | The desired recording state                      |
| `PUT  /v1/writes/devices/{id}/metadata/{field}`        | Write a metadata register (e.g. `title`)         |
| `PUT  /v1/writes/devices/{id}/settings/{field}`        | Write a device setting                           |
| `GET  /v1/writes/devices/{id}/history`                 | Writes submitted against this device             |
| `…/groups/{id}/…`                                      | Every device route above, fanned out across a group |
| `GET  /v1/writes/{id}`                                 | One write's outcome                              |

**Inventory** — change the fleet without touching a file:

| Route                                            | Does                                                      |
| ------------------------------------------------ | --------------------------------------------------------- |
| `GET/POST /v1/inventory/devices`                 | List or add devices                                        |
| `GET/PUT/DELETE /v1/inventory/devices/{id}`      | Read, replace, or remove one                               |
| `GET/POST /v1/inventory/groups`                  | List or add groups                                         |
| `GET/PUT/DELETE /v1/inventory/groups/{id}`       | Read, replace, or remove one                               |
| `GET  /v1/inventory/config/export`               | The running fleet as a loadable document (`?format=toml\|yaml\|json`) |
| `POST /v1/inventory/config/reset`                | Re-read `inventory.config_path` and adopt it wholesale      |

`config/export` is how a fleet edited at runtime becomes a file you can put in
version control: save it under the extension you asked for and the inventory
reads it back unchanged. The export is an inventory holding only the `sismatic`
section, since sismatic never reads the other sections of the inventory it
loaded. Do not save it over a shared inventory; paste its `sismatic` section
into that file instead. Every key is written out explicitly rather than left to
inherit, because a device exported with blank keys would re-resolve against whatever
`defaults` the importing file happens to carry — a different device, silently.

Passwords are **excluded** unless you ask for them with `?include_secrets=true`, which
means a plain export is not directly loadable: the credentials come back from
`defaults`, an environment variable, or a secret store. That trade is deliberate — an
export lands in shell history, ticket attachments and CI logs, and a plaintext recorder
password in any of those outlives every process that could have rotated it. Turn it on
only for an export going straight to a file a secret manager owns.

**Operations:** `GET /health_check`, plus `/v1/config` as described above.

## Concepts

### Warm versus cold connections

The premise is that SSH handshakes are expensive, so a preestablished — "warm" —
connection matters for runtime responsiveness.

Device connections are **lazy by default**: the connection is established when the
first instruction is sent. After that, the SSH layer keeps it alive until the device
itself terminates it for inactivity — five minutes on many devices — after which it
goes cold and is reestablished on the next instruction.

Setting **`eager`** opens connections up front instead, paying the full handshake at
startup for maximum responsiveness later. **`sis_keepalive_secs`** keeps them warm by
sending a benign instruction on an interval, resetting the device's inactivity timer.

`eager` is a *standing* intent to hold a warm connection, not a one-time connect at
startup. A device that is unreachable when the process starts — or that drops later —
would otherwise stay cold until the next real instruction. **`eager_retry_secs`**
closes that gap: while a device is eager but cold, a background task re-attempts the
handshake on this interval until the device answers and returns to the keepalive
cadence. Set it to `0` to give up after the first failed connect.

Because a device holds a single connection, every caller that wants an unreachable
device would otherwise pay its own `connect_secs` to rediscover the same fact — and
pay it serially, queued behind one another. A fleet poller running one loop per
(device, field) turns a single dead SMP into dozens of full connect timeouts per
round. **`cold_backoff_secs`** stops that: a failed dial is remembered, and callers
arriving before the window closes fail immediately instead of dialing. One dial per
window tests the device on everyone's behalf. This applies to every device, eager or
not, since it is a property of the connection rather than of the keep-warm intent.

The two settings are complementary rather than overlapping. For an eager device the
keepalive task deliberately dials *through* the backoff window — it is the component
whose job is re-testing a device that is down — so the re-dial cadence stays exactly
`eager_retry_secs`, and `cold_backoff_secs` only holds off everyone else in between.
For a lazy device there is no such task, so the window closing is what lets the next
instruction re-test the device.

### Device groups

A group bundles several devices behind a single id so they act as one. The motivating
case is more than one recorder in the same physical room that must start together:
address the group and every member receives the instruction at once, rather than one
after another.

A group is an `id`, the `devices` it contains, and a barrier policy. Each member must
name a device defined elsewhere in the same file. Group ids share the device id
namespace, so a group may not reuse a device's id, and any id resolves to at most one
device or group.

Sending to a group fans the instruction out concurrently — each member's exchange is
dispatched before any is awaited — over the members' own warm connections. A group
holds the same device handles the registry hands out, so grouping changes nothing
about a device's connection reuse or self-healing. A group run reports *every*
member's outcome: on success the members' replies tagged by device id, and on any
failure exactly which members failed and why, so a partial failure is surfaced
rather than hidden.

On the write side a group command is expanded into one row per member and all of them
are held until each is ready to go, so the group acts in unison. `barrier_timeout_secs`
bounds that wait; `barrier` says what happens when it expires with members missing —
`fail_batch` fails the whole batch, `dispatch_ready` sends to whoever arrived.

Across the facades, a group id is accepted anywhere a device id is:

- **HTTP**: `POST /v1/writes/groups/room-5/recording/start` records one write per
  member; `GET /v1/reads/groups` reports every group's state, and
  `GET /v1/inventory/groups` lists the configured groups.
- **CLI**: `sismatic command room-5 start` runs `start` on every member and prints one
  `device-id: value` line per member; `sismatic groups` lists group ids.
- **Python**: `sis.command("room-5", "start")` returns a `dict` keyed by member id (a
  single device still returns its scalar value); `sis.groups()` lists group ids.

### Field vetoes

A field can be unanswerable because an operator *said so* or because the device *keeps
saying so*. Only the first is configuration.

**`disabled_fields`** is declared and immutable — part of a device's identity. Editing
it produces a different device with a different internal uuid, which is what lets a
running registry tell a device that changed from one that was merely re-read. Use it
for fields a unit will refuse forever: an SMP whose stream 2/3 features are unlicensed
answers those queries with an error code every time, so naming them means they are
never asked for at all.

The inferred set is runtime *observation*: after **`auto_disable_after`** consecutive
refusals, a field is taken out of the schedule. It is held by the registry against a
device id and outlives any one device config — putting it in the file instead would
mean the system replaced a device, and dropped its warm SSH session, every time it
learned something. Only the sync driver counts refusals, because only a repeating
caller can observe "consecutive": a refused hand-issued write is evidence of nothing,
which keeps a one-off from disabling a field the fleet depends on. Any refusal counts,
not only `E13` — to a scheduler every code means the same thing, namely that the device
read the verb, decided against it, and will decide against it again.

**`self_heal_secs`** is how long a disabled field waits before being tried again; `0`,
the default, never retries.

The two halves close into a discovery loop:
`GET /v1/inventory/config/export?promote_auto_disabled_fields_to_disabled_fields=true`
writes each device's *inferred* vetoes into its `disabled_fields`, so committing the
result makes them permanent — and free, since a declared veto costs no poll loop at
all where an inferred one costs a timer tick. Only fields actually disabled are
promoted: one still being watched, refused once against a threshold of two, is
evidence of nothing yet.

### Retention and the memory budget

The store bounds what it keeps. This matters most for the in-memory store, whose
history would otherwise grow for as long as the process runs — making memory use a
function of uptime rather than of the fleet.

Prefer a **rolling window** for `retain`: it is the only form whose memory cost stops
growing. A fixed floor widens by a day every day, so it needs `max_memory` under it.

`max_memory` is a cap, not a reservation — nothing is allocated up front — and it is
enforced on **every write**, not at each cleanup, so a burst arriving between sweeps
cannot exhaust the machine. When the store is full the oldest reads go first, across
the whole fleet rather than per device.

The budget is a backstop, not the plan. `retain` is what an operator reasons about;
`max_memory` catches the case where the retention window turned out to cost more than
expected, because the bytes it costs depend on the fleet size and the poll schedule. A
`"*"` wildcard at 300s is roughly nine thousand reads per device per day, so a
fifty-device installation writes something like half a gigabyte a week — which is why
the default window is a day and not a month. If the budget starts discarding reads the
window would have kept, the server says so and names both settings.

The latest reading of each field is never expired or evicted. It is bounded by the
configuration rather than by uptime, and dropping it would make a recorder that went
quiet look like one that never reported.

## Clients

Every client below talks to a running `sismatic-server` over its HTTP API, the
way `docker` talks to `dockerd`, so everything the server guarantees applies to
every call: one owner per device, group commands that start together, and
refusals while a recording is in progress. None of them can reach a recorder any
other way; the workspace's dependency check enforces that for the Rust crates,
and the Python package's own checks for `sismatic.client`.

### sisctl

```console
$ sisctl --host unix:///run/sismatic/sismatic.sock health   # or --host 10.0.0.5:8080
$ sisctl device ls
$ sisctl read get atrium-101 firmware        # the stored read, with when it was taken
$ sisctl meta set room-5 title "Week 4 — Lecture"
$ sisctl record start room-5                 # waits for every member's answer
$ sisctl record stop room-5 -d               # returns the write ids at once
$ sisctl write wait <id>...
$ sisctl reboot atrium-101 --yes
```

- **Which server.** `--host`, else `SISMATIC_HOST`, else a named context
  (`sisctl context create staging --server unix:///run/sismatic/sismatic.sock --use`),
  else `http://127.0.0.1:8080`. `http://HOST:PORT` reaches a server on another
  machine; `unix:///PATH` reaches one on this machine through its
  [`http.socket`](#http).
- **Ids.** Devices and groups share one namespace, so `room-5` alone says which;
  `--device` or `--group` skips the lookup.
- **Writes wait** for the device's answer and print its echo; `-d` returns as soon
  as the server has queued them. Each write carries an idempotency key, so a
  retried command never starts a second recording; `--key` lets a script choose
  it. A metadata or setting name the server's catalog does not list is refused
  with a `400`, and nothing is queued.
- **Output** is a table on a terminal and JSON otherwise (`-o json|yaml|table`,
  `-q` for ids only).
- **Exit codes**: 0 ok, 1 other, 2 usage or a bad name, 3 not found, 4 refused
  by the recorder's state (already recording, metadata frozen, …), 5 device
  error, 6 write failed, 7 write canceled, 8 timed out waiting (still queued),
  9 server unreachable.
- `reboot`, `device rm`, `group rm`, `inventory reset` and `config patch` ask
  first, and need `--yes` when stdin is not a terminal.

`nix run .#sisctl -- --help`, or `nix build .#sisctl`. `sisctl direct` is the
one command that does not go through the server; see
[Direct use without a server](#direct-use-without-a-server).

### sisctl mcp

The same operations as MCP tools, over stdio, for an agent:

```console
$ claude mcp add sismatic -- sisctl --host unix:///run/sismatic/sismatic.sock mcp --read-only
```

Tools are generated from the operation table in `sismatic-client`, so each tool
is the command of the same name (`record_start` is `sisctl record start`), with
the same parameters, the same JSON result and the same refusals. Reads carry
`readOnlyHint`; reboots, removals and config patches carry `destructiveHint` and
are hidden unless allowed by class: `--allow reboot,inventory,config`.
`--read-only` exposes reads only. A tool error carries the server's code,
rejection and the exit code the command would have returned.

### Python: sismatic.client

```console
$ pip install sismatic
```

```py
from sismatic import Client

with Client("unix:///run/sismatic/sismatic.sock") as c:
    print(c.device("atrium-101").field("firmware"))
    c.group("room-5").start_recording().wait(timeout=30)
```

Pure Python (3.10+, `httpx` and `pydantic`), with models generated from the
server's OpenAPI document and field names as `Literal` types generated from its
catalogs, so a misspelled field is a type error. It is half of the one
`sismatic` package; the other half is `sismatic.direct`, below, and importing
the client never loads it. See the package's
[README](./clients/python/README.md).

## Direct use without a server

Two front-ends drive recorders directly over SSH, with no server, store or relay
in between. They read the **same inventory** described above, and they bypass
every guarantee the server gives, which suits a bench with no server and is the
reason not to use them on a fleet.

### sisctl direct

```console
$ sisctl direct --config inventory.yaml ids
$ sisctl direct --config inventory.yaml groups
$ sisctl direct --config inventory.yaml query atrium-101 firmware
$ sisctl direct --config inventory.yaml command room-5 start
$ sisctl direct --config inventory.yaml register atrium-101 title "Week 4 — Lecture"
```

`sisctl direct` hands everything after `direct` to a separate program,
`sisctl-direct`, which it looks for beside `sisctl`, then on `PATH`; both ship
in the release tarball and in `nix run .#sisctl`. `sisctl` itself never links
the device code, which is what keeps every other `sisctl` command, and
`sisctl mcp`, behind the server. `sisctl mcp` does not offer `direct`.

### Python: sismatic.direct

```console
$ pip install sismatic
```

```py
from sismatic.direct import Sis

with Sis.from_file("inventory.yaml") as sis:
    sis.register("atrium-101", "title", "Week 4 — Lecture")
    sis.command("room-5", "start")   # -> {'atrium-101': 'RcdrY1', 'annex-far': 'RcdrY1'}
# every SSH connection is closed on exit
```

The driver is compiled Rust, in the `sismatic-native` package, which
`pip install sismatic` adds on Linux (x86_64 or aarch64, glibc or musl) and on
macOS with Apple silicon. Elsewhere `sismatic.client` installs alone, and
`import sismatic.direct` says the driver has no build there; nothing is ever
compiled at install time. `Sis.from_file` picks the deserializer from the
extension; `Sis.from_config(mapping)` takes an already-parsed mapping shaped the
same way. A type stub ships with the driver, so editors and `mypy` see full
signatures including the accepted instruction names.

Full API docs: <https://metzenseifner.github.io/sismatic/> ·
[README](./clients/python/README.md)

## Architecture

The load-bearing rule is that **neither the request side nor any client has a compile
path to `sismatic-core`**; only the two direct facades, `sisctl-direct` and the
driver behind `sismatic.direct`, do, on purpose.
The two halves of the system meet across a storage port, and only the composition root
knows the read and write traits are one object.

| Crate                                                             | Role                                                                    |
| ----------------------------------------------------------------- | ----------------------------------------------------------------------- |
| [`sismatic-server`](./crates/sismatic-server/README.md)           | **The composition root.** Reads both documents, starts sync, the relay, and the API on one runtime. |
| [`sismatic-core`](./crates/sismatic-core)                         | The SIS protocol model, the device/SSH layer, and the devices-config loader. |
| [`sismatic-http-api`](./crates/sismatic-http-api)                 | The read side: an actix-web application over the store's `ReadStore` port. |
| [`sismatic-api-types`](./crates/sismatic-api-types)               | The wire contract — serde DTOs, no logic, no I/O, no internal dependencies. |
| [`sismatic-store`](./crates/sismatic-store)                       | The storage port: `WriteStore`, `ReadStore`, and `Lifecycle`.             |
| [`sismatic-store-memory`](./crates/sismatic-store-memory)         | The in-memory adapter the server runs on today and the tests run on always. |
| [`sismatic-sync`](./crates/sismatic-sync)                         | The poll loops, and the only place the device model and the wire contract meet. |
| [`sismatic-intent-relay`](./crates/sismatic-intent-relay)         | Drains queued write intents from the outbox to devices.                  |
| [`sismatic-client`](./crates/sismatic-client)                     | The HTTP client library: TCP or Unix socket, typed errors, idempotent writes, the operation table. Depends on the wire contract only. |
| [`sisctl`](./crates/sisctl)                                       | The command line of the server, and its MCP mode. Built on `sismatic-client`. `sisctl direct` runs `sisctl-direct`. |
| [`sisctl-direct`](./crates/sisctl-direct)                         | The command line behind `sisctl direct`: dials devices directly, no server. |
| [`sismatic` (Python)](./clients/python/README.md)                 | The Python package: `sismatic.client` (pure Python, through the server) and `sismatic.direct`. Outside Cargo. |
| [`sismatic-python-facade`](./crates/sismatic-python-facade/README.md) | The compiled driver behind `sismatic.direct`, published as `sismatic-native`: blocking, an `abi3` wheel. |

## Development

Everything is a flake output, and CI is only a dispatcher over these — no build logic
lives in the workflow.

```console
$ nix develop                          # the pinned toolchain plus every check's dependencies
$ nix flake check                      # every check; must pass
$ nix flake check --all-systems
$ nix build .#checks.<system>.<name>   # one check
$ nix build .#server-release           # the publishable server tarball
$ nix run   .#build-wheel              # the portable sismatic-native wheels
$ nix build .#python-wheel             # the pure sismatic wheel
$ nix run   .#docs -- serve            # the API doc site
```

Inside the dev shell the usual cargo workflow applies:

```console
$ cargo test --workspace
$ cargo clippy --workspace --all-targets
$ cargo fmt
```

> [!NOTE]
> `nix flake check` evaluates from a git-tracked source tree, so a new file must be
> `git add`-ed before the sandbox can see it.

### The simulated device

A real SSH server that behaves like an Extron SMP, for developing against when the
hardware is in a lecture hall. It ships with the `simulator` feature of
`sismatic-core` and is the same code the integration tests bind, so what it answers
is what CI exercises.

```console
$ cargo run -p sismatic-core --features simulator --bin simulated-device
```

Everything it answers is derived from the instruction catalogs rather than from a
table of request bytes to reply bytes. A second, hand-maintained copy of the protocol
would rot the moment a payload or a parser changed, and it would do so silently — the
failure would surface as a mysterious `exchange_timeout`, not a compile error. So the
config names *fields*, and "well-typed" means the production parser accepts what the
simulator would put on the wire. `--check-config` reports every disagreement in one
pass, and the drift guards in CI assert there are none:

```console
$ cargo run -p sismatic-core --features simulator --bin simulated-device -- --check-config
<built-in config>: ok
```

#### Simulating a license

An SMP sells its second and third stream as licensed options, and a unit without the
license does not answer those fields with a default — it refuses them, with a SIS
error code, every time. That is what [field vetoes](#field-vetoes) exist for, and it
is the one device behaviour that is hard to rehearse without a base unit on the bench.

```console
$ simulated-device --licensed-streams 1      # a base unit
$ simulated-device --licensed-streams 1,2    # Dual Mode, no Confidence stream
$ simulated-device --unlicensed-field SNMP_STATE
```

`--licensed-streams 1` refuses fourteen fields across streams 2 and 3 — the names, the
enable states, the push URLs, the push enables and the live states — without any of
them being named: which stream a field belongs to is read out of its canonical name,
so a stream field added to the catalog is classified the moment it is named. The
client sees what it would see from real hardware:

```console
$ sismatic query base-unit stream_2_name
Error: device refused `STREAM_2_NAME` with E13: invalid parameter (number is out of range)
```

A refusal is deliberately not the same as an unset field, which the simulator answers
with silence. The client routes the two differently — a refusal is a completed
exchange that happens to say no, so it feeds `auto_disable_after`, while silence is
indistinguishable from a broken connection and feeds `exchange_timeout` — so a
simulator that conflated them could not drive the mechanism it exists to test.

#### Configuration

Three layers, each beating the one before it: the built-in config, then a `--config`
file, then the individual flags. `--print-config` reports what a combination resolved
to, including every field it will refuse.

| Flag                  | Meaning                                                                     |
| --------------------- | --------------------------------------------------------------------------- |
| `--config`            | Device config (YAML). Defaults to the compiled-in fixture, so the binary runs from any directory. |
| `--licensed-streams`  | Stream indices this unit has: `1`, `1,2`, `all`, `none`. Replaces the file's list. |
| `--unlicensed-field`  | Refuse this field by name, whatever stream it belongs to. Repeatable.        |
| `--refusal-code`      | The SIS code refusals answer with, without the `E`. Defaults to `13`.        |
| `--field NAME=VALUE`  | Seed one field's initial value. Repeatable, and canonicalised through the catalog. |
| `--username`, `--password` | The credentials it accepts.                                            |
| `--host`, `--port`    | Where it listens. Defaults to `127.0.0.1:2222`.                             |
| `--stdout`            | Answer on stdout rather than the extended-data stream real hardware uses.    |
| `--log-level`         | Also read from `RUST_LOG`.                                                   |
| `--check-config`      | Validate against the instruction catalog and exit.                           |
| `--print-config`      | Print the resolved configuration and exit.                                   |

The config file is the same shape, with the license beside the fields:

```yaml
username: admin
password: extron

licensed_streams: [1]            # a base unit
unlicensed_fields: [SNMP_STATE]  # anything else this unit refuses
refusal_code: 13

fields:
  FIRMWARE: "3.06"
  STREAM_1_NAME: Archive Channel A
  # ... every field in the catalog; --check-config names the ones you missed
```

Config is the *initial* state, not a fixed answer table: register and setting writes
overwrite a field, and recording commands rewrite `RUNNING_STATE`. The license is the
exception — it is what the unit *is*, and no request changes it.

#### A recorder with recordings in it

`RECORDING_EVENTS` is the one field whose reply is a **list** rather than a line: the
device answers the recorder's own table, one JSON object per line. A list does not
fit in a YAML scalar or a `--field NAME=VALUE` flag, so that field takes a document —
the same list folded into one JSON object under one key:

```yaml
fields:
  RECORDING_EVENTS:
    recording_events:
      - db_id: 1
        start: 1767879511          # epoch seconds, as the device sends it
        identifier: sim-smp-351_20260108-143831
        creator: c900011
        title: Lecture 1
        state: 11
        media_present: "true"      # the device really does send a string
        package: /var/internal/sim-smp-351_20260108-143831
      - db_id: 2                   # a sparse row: absent fields stay absent
        start: 1767883456
        identifier: sim-smp-351_20260108-154417
        package: /var/internal/sim-smp-351_20260108-154417
```

`recording_events: []` is a recorder that has never recorded — an *answer*, and not
the same thing as leaving the field out, which is silence and reaches the client as a
command timeout.

A real recorder holds hundreds of rows, which belong in a file rather than in a device
config. The same document, named:

```yaml
fields:
  RECORDING_EVENTS:
    file: ./recordings.json
```

Relative paths are resolved against the process working directory, because a device
config can also be the compiled-in one, which has no directory of its own. An
unreadable or malformed file fails the load naming the path, rather than leaving the
field empty and claiming later that the recorder has nothing. Capturing a table off
real hardware gives lines rather than a document, which `jq -s` folds:

```console
$ sismatic query hall-a recording_events > rows.jsonl
$ jq -s '{recording_events: .}' rows.jsonl > recordings.json
$ simulated-device --config ./device.yaml --check-config
./device.yaml: ok
```

Only `db_id` is required. `start`, `state` and `media_present` stay absent when the
document omits them — a firmware that does not report one is making a different claim
than a `0` — and keys the type does not name are preserved verbatim, so a document can
describe a firmware that reports more than this one does. `--check-config` feeds the
rendered table to the client's own parser, like every other field.

#### A fleet of them

`simulated-fleet` takes the same `inventory.yaml` the server does and serves a
simulated SMP for every device in it, from one process:

```console
$ cargo run -p sismatic-core --features simulator --bin simulated-fleet -- \
    inventory.yaml --host 127.0.0.1 --port-base 2401
```

The file is read by `devices::config::load` — the same function the server's
composition root calls — so `defaults` inheritance, the one id namespace and the
canonicalisation of `disabled_fields` behave here exactly as they do in
production, because they are. A device's `disabled_fields` becomes that unit's
refusal set, so the document's claim about a recorder is the simulated recorder's
behaviour rather than a note beside it. `--port-base 0` lets the kernel pick every
port; `--dry-run --json` prints the placement without binding it, which is enough
to generate the inventory that points a server at the simulated fleet. The
input is a real inventory, so passwords are masked in the report unless
`--show-credentials` is given.

`--device-config-for ID=FILE` gives one device its own template, so a single fleet
can carry several configurations at once — a base unit beside fully-loaded ones,
older firmware in one wing, a room whose alarms are already firing:

```console
$ simulated-fleet inventory.yaml --port-base 2701 --device-config-for annex-7=./base-unit.yaml
```

With the server pointed at such a fleet, everything above the transport is the
production stack. [Simulated SMPs](./crates/sismatic-core/docs/simulator.md) covers
both binaries, the template ladder and what the inventory does and does not decide.

## Documentation

| Where                                                                 | What                                              |
| --------------------------------------------------------------------- | ------------------------------------------------- |
| `/api` on a running server                                            | Interactive API reference, generated from the code |
| [Server README](./crates/sismatic-server/README.md)                   | The server's own notes on configuration and reload |
| [Simulated SMPs](./crates/sismatic-core/docs/simulator.md)            | One simulated device, or a whole simulated building |
| [Python API reference](https://metzenseifner.github.io/sismatic/)     | The full `Sis` surface, built from [`docs/`](./docs) with `nix run .#docs` |
| [![Ask DeepWiki](https://deepwiki.com/badge.svg)](https://deepwiki.com/metzenseifner/sismatic) | Ask questions about this codebase |

## License

[ECL-2.0](./LICENSE) — the Educational Community License, Version 2.0.
Copyright 2026 Jonathan L. Komar.
