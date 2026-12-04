---
title: The dependency-graph check
subtitle: How sismatic states its architecture as data and fails the build when a crate leaves it
tag: nix/dependency-graph
roles:
  - key: crate
    tint: tBlue
    token: from
    meaning: "the crate that depends: the source of an edge"
    words: []
  - key: target
    tint: tOrange
    token: to
    meaning: the crate depended on, the target of an edge
    words: []
  - key: kind
    tint: tPurple
    token: kindOf
    meaning: the kind of a crate, $\kappa(c)$
    words: [kindOf, kindsOfCrate, kindNames]
  - key: allowed
    tint: tGreen
    token: may-depend-on
    meaning: "the kinds a kind may depend on: one row of $M$"
    words: [may-depend-on, dev-may-depend-on, allowedKinds]
  - key: port
    tint: tYellow
    token: port-users
    meaning: a store port (trait) and who may name it
    words: [port-users, disallowed-types, ReadStore, DynReadStore, WriteStore, DynWriteStore, Lifecycle, DynLifecycle, DeviceCatalog, DynDeviceCatalog, DeviceStatus, DynDeviceStatus, GroupState, DynGroupState, WriteSubmit, DynWriteSubmit, WriteLog, DynWriteLog, WriteDrain, DynWriteDrain, Reconcile, DynReconcile]
  - key: instab
    tint: tPink
    token: showI
    meaning: instability $I = C_e/(C_e+C_a)$ and its parts
    words: [ce, ca, showI, atLeastAsUnstable]
  - key: opt
    tint: tOpt
    token: exceptions
    meaning: "gray: dev-only edges and the transitional exception"
    words: [exceptions, isException, dev-dependencies]
raw-latex: []
---

#### Where the name comes from {.unnumbered}

*Dependency* is *depend* plus the suffix *-ency*; *depend* came through Middle
English *dependen* and Old French *dependre* from Latin *dēpendeō*, *dē-* plus
*pendeō*, "to hang down from" (Wiktionary, entries *dependency*, *depend*,
*dependeo*, retrieved 2026-12-03). *Graph* is a clipping of *graphic formula*,
attested from 1878 (Wiktionary, entry *graph*). In this unit a dependency graph
is a directed graph whose vertices are the [12]{.value of="crates"} workspace
crates and whose arcs are the entries of their `[dependencies]`,
`[dev-dependencies]`{.role-opt} and `[build-dependencies]` tables. *Cohesion*
came through French *cohésion* from Latin *cohaesiō*, "a sticking together"
(Wiktionary, entry *cohesion*); Stevens, Myers and Constantine, "Structured
Design" (*IBM Systems Journal* 13(2), 1974), use *coupling* and *cohesion* as
the two measures of a module split.

::: tldr
The workspace declares, in `Cargo.toml`, which *kind* each crate is and which
kinds a kind may depend on. A Nix function reads every manifest, compares each
internal dependency with that declaration, and fails `nix flake check` with
the edge, both kinds and the allowed list. The same declaration generates each
worker's `clippy.toml`, so a crate that may hold only two store ports cannot
name a third. Try it:

```console
nix flake check                                                    # runs dependency-graph with the rest
nix log .#checks.aarch64-darwin.dependency-graph                  # the edge count and the instability table
cargo tree -p sismatic-http-api -e normal,build -i sismatic-core  # is there a path? (run T1)
cargo tree -p sismatic-sync -e normal -i sismatic-core --depth 1  # who uses the device model? (run T2)
cargo clippy --workspace --all-targets -- --deny warnings         # enforces each clippy.toml
```

Run T1 answers ``did not match any packages``{.quote of="T1"}: the request
side has no path to the device model. Run T2 lists
``sismatic-sync v``{.quote of="T2"} and ``sismatic-translate v``{.quote of="T2"}
as the crates that use `sismatic-core` directly.
:::

#### Learning objectives {.unnumbered}

After this unit you can

1. tell which conventions of the check are this project's and which it adopts
   from Cargo, Clippy, cargo-deny and Nix (@sec:provenance);
2. explain how `nix/dependency-graph` reads `[workspace.metadata.architecture]`
   and where clippy takes over (@sec:mechanics);
3. read a `kinds` entry and predict whether a new `[dependencies]` line passes
   (@sec:showcase);
4. trace each segment of a failure message to the Nix expression that wrote it
   (@lst:anatomy);
5. state the matrix rule, the closure proposition and the stable-dependencies
   rule as formulas, and prove the closure proposition (@sec:algebra);
6. decide between this check, a cargo-deny wrapper ban and a crate split for a
   new constraint (@sec:alternatives);
7. add a crate to the workspace and get it past the check in four measured
   steps (@sec:worked).

#### Prerequisites {.unnumbered}

Cargo workspaces and the three dependency tables (*The Cargo Book*,
"Specifying Dependencies"); Nix expressions at the level of `let`, `map`,
`builtins.filter` and `lib.assertMsg` (nixpkgs manual, "lib.asserts"); Rust
traits used as `Arc<dyn Trait>`.

#### Legend {.unnumbered}

Each tint follows one datum through every surface of this unit: metadata, Nix,
manifests, `clippy.toml`, Rust, failure output, tables and prose. Crate names
carry the crate tint or the target tint by their position in an edge.

::: {.generated of="role-legend"}
:::

Untinted code is the fixed text of the check, the same for every edge. Lines
that start with `# Principle:` or `# Think:` print in the hue of the *How to
think* box. Badges: [N]{.badge} necessary, [F]{.badge} flexible,
[A]{.badge} advanced.

::: keyidea
An architecture rule that lives in prose drifts; this one is a `kinds` table
in `Cargo.toml` (lines
[]{.src-line file="Cargo.toml" start="# The wire contract: serde DTOs" end='"worker",'})
that a pure Nix function evaluates on every `nix flake check`. An edge between
the two device-side peers, [sismatic-intent-relay]{.role-crate} →
[sismatic-sync]{.role-target}, fails with the message of @lst:m3.
:::

#### Terminology {.unnumbered}

A *kind* is a named class of crates, a term of this project (@tbl:ours),
declared under `[workspace.metadata.architecture.kinds]`; "role" in this unit
means only a tint role of the legend. An *edge* is one entry of a dependency
table, a record with the fields `from`{.role-crate}, `to`{.role-target} and
`kind`, whose third field (the *edge kind*: `normal`, `dev` or `build`) names the table
(`lib.nix`, lines
[]{.src-line file="nix/dependency-graph/lib.nix" start="tablesOf =" end=") members"});
that third field is Cargo's dependency kind, a different thing from our kind
(@sec:provenance). An *internal* edge targets a workspace member and is not a
self-edge (line
[]{.src-line file="nix/dependency-graph/lib.nix" start="internal = builtins.filter"});
a *linking* edge is an internal edge whose edge kind is not `dev` (line
[]{.src-line file="nix/dependency-graph/lib.nix" start="linking = builtins.filter"}).
A *config entry* is one key of the TOML document, for example
`may-depend-on`{.role-allowed} under `kinds.inbound`. A *port* is a trait in
`sismatic-store` that a crate holds as `Arc<dyn Trait>`, for example
`WriteDrain`{.role-port}. The *projection writer* is `sismatic-sync`: it
writes what devices report into the store's observation model. *Engine* does
not occur in this unit; the evaluator of the check is the Nix evaluator, and
*build* means building a derivation.
