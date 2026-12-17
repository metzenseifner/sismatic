# sismatic

Drive [Extron](https://www.extron.com/) SIS recorders from Python, in one of two
ways:

```console
pip install sismatic
```

```py
from sismatic import Client          # through sismatic-server's HTTP API

with Client("unix:///run/sismatic/sismatic.sock") as c:
    c.group("room-5").start_recording().wait(timeout=30)
```

```py
from sismatic.direct import Sis      # straight to a recorder over SSH

with Sis.from_file("inventory.toml") as sis:
    sis.register("atrium-101", "title", "Week 4 — Lecture")
    sis.command("atrium-101", "start")
```

`sismatic.client` goes through a running server, so every guarantee the server
gives applies; use it wherever a fleet is run. `sismatic.direct` dials the
recorders itself, which suits a bench with no server. See **[Clients](clients.md)**
for the HTTP client and the command line, and the **[API Reference](reference.md)**
for `sismatic.direct`, generated from its type stub.

`sismatic.direct` is a thin layer over the compiled Rust core, installed with
`sismatic` on Linux and Apple-silicon macOS. Source, issues, and the other
crates (the server, `sisctl`) live in the
[GitHub repository](https://github.com/metzenseifner/sismatic).
