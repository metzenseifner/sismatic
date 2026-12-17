# Element by element {#sec:elements}

::: tldr
The check has eight elements; two are necessary for any version of it, four
are flexible, and two are advanced. Each subsection gives the code, a failure
from @tbl:mutations, and when the element is not needed.
:::

::: {.generated of="mutations" #tbl:mutations}
::: caption
The mutation runs. Each row is one change to a copy of the repository, made
and judged by the docs build: the dependency-graph rules of `lib.nix` (M and
B runs), `cargo clippy --workspace --all-targets` (M9), cargo-deny's `bans`
check (M10, M11) or `cargo metadata` (C1). "Caught by" names the rule of
`lib.nix` or the tool that rejects the change.
:::
:::

## Kind map [N]{.badge} {#el:kindmap}

::: tldr
Every member gets one kind and no second one, or evaluation stops before any
edge is judged.
:::

The kind map is the function `kindOf`{.role-kind} from crate names to kind
names, built from the `crates` lists of @lst:showmeta. It is necessary because
every later rule asks for `kindOf`{.role-kind} of both ends of an edge, and
`lib.head` of an empty list fails with
`builtins.head`{.quote of="K0-nohead"}
`called on an empty list`{.quote of="K0-nohead"}, which names no crate (run
K0-nohead). A workspace of one crate does not need it.

::: {.stanza #lst:kindmap}
```{.nix .roles file="nix/dependency-graph/lib.nix" start="------ kinds" end="kindOf = c: lib.head"}
```

```{.nix .roles file="nix/dependency-graph/lib.nix" start="unkinded = builtins.filter" end=") kindNames;"}
```

```{.nix .roles file="nix/dependency-graph/lib.nix" start="kinds =" before="forbidden = forbidden:" gap="the other phases, and the messages up to the first"}
```

::: caption
`nix/dependency-graph/lib.nix`: the kind map, and the message of the rule
`kinds`. The `# Principle:` line states the principle the rule tests.
:::
:::

::: {.stanza #lst:m5}
```{.out evidence="M5" tint-crate='«sismatic-translate»'}
```

::: caption
The message of M5.
:::
:::

::: think
Test the four lists of the rule `kinds` as one condition, so that one run
reports every gap (@lst:m5 prints all four headings). `unknownTargets`
catches a misspelled kind in `may-depend-on`{.role-allowed}, which would
otherwise allow nothing and fail every edge of that kind.
:::

## Kind matrix [N]{.badge} {#el:matrix}

::: tldr
An internal edge passes when the target's kind is in the source kind's
`may-depend-on`{.role-allowed} list, or in `dev-may-depend-on`{.role-allowed}
for a dev edge.
:::

@sec:showcase walks through the matrix for one edge. The matrix is
necessary: without it the check reduces to the kind map and the reports. M2
shows the one row with an empty list, and the message ends in
`(no other workspace crate)`{.quote of="M2"}, the text that `showKinds`
(line []{.src-line file="nix/dependency-graph/lib.nix" start="showKinds = ks:"})
prints for `[ ]`. M8 shows that an optional dependency is judged like any
other: the edge [sismatic-http-api]{.role-crate} →
[sismatic-intent-relay]{.role-target} with `optional = true` fails the rule
`forbidden`, as the comment at line
[]{.src-line file="nix/dependency-graph/lib.nix" start="# Think: an optional dependency"}
states.

M3 joins the two device-side peers, [sismatic-intent-relay]{.role-crate} →
[sismatic-sync]{.role-target}; kind `worker` does not list itself, so a
worker does not depend on a worker.

::: {.stanza #lst:m3}
```{.out evidence="M3" tint-crate='«sismatic-intent-relay» ->' tint-target='-> «sismatic-sync»' tint-allowed='may depend on: «domain, contract, ports, mapping»'}
```

::: caption
The message of M3.
:::
:::

::: think
Judge a build edge as a normal edge (`allowedKinds`{.role-allowed} adds
`dev-may-depend-on`{.role-allowed} only for `"dev"`), because a build script
links into the crate it builds.
:::

## Exceptions [F]{.badge} {#el:exceptions}

::: tldr
An exception admits one named edge, with a reason, and fails the check once
no manifest has that edge.
:::

`Cargo.toml` holds no exception. The last one admitted the old command
line's edge to `sismatic-core`, marked transitional until a client that goes
through the HTTP API replaced it. That client is [sisctl]{.role-crate}, of
kind `client`, and the old command line became `sisctl-direct`, of kind
`facade`, whose matrix row allows the edge (`sisctl direct` runs it as a
separate program, so `sisctl` gains no edge); so the exception went, and the stale rule
below is what made it go. The element is flexible: a workspace whose matrix
covers every edge needs no exception, and the alternative to one is a new
kind, as here. Use an exception when one edge is deliberate and no other edge
between the same two kinds is.

::: {.stanza #lst:exceptions}
```{.nix .roles file="nix/dependency-graph/lib.nix" start="exceptions = arch.exceptions" before="# Principle: allowed edges are a relation"}
```

```{.nix .roles file="nix/dependency-graph/lib.nix" start="# Think: an exception with no edge" end=") exceptions;" gap="the matrix, @lst:shownix"}
```

::: caption
`nix/dependency-graph/lib.nix`: `isException`{.role-opt} matches all three
fields of the edge, and an exception without an edge is stale.
:::
:::

::: {.stanza #lst:m4}
```{.out evidence="M4" tint-crate='«sisctl-direct» ->' tint-target='-> «sismatic-store-memory»'}
```

::: caption
The message of M4.
:::
:::

::: think
Treat an exception as a debt with a due date: the rule for stale exceptions
fails as soon as its edge goes, so the entry cannot outlive it (M4). That is
how the old command line's exception ended: once `sisctl-direct` was a facade, the
entry named an edge the matrix already allowed, and deleting it was the fix.
:::

## Reachability [F]{.badge} {#el:reach}

::: tldr
A reachability rule forbids every path, of any length, from some kinds to
others; it holds even where an exception admits the first edge.
:::

The rule in `Cargo.toml`
(line []{.src-line file="Cargo.toml" start="[[workspace.metadata.architecture.unreachable]]"})
says that [contract, ports, store-adapter, inbound, client-library, client]{.value of="unreachable:from"}
reach none of [domain, mapping, worker]{.value of="unreachable:to"}. It is
flexible: with the current matrix no allowed edge opens such a path
(@prop:closure), so the rule matters once an exception or a matrix edit is
added. It is the executable form of its `reason`,
"[the request side reaches a device only by appending an intent to the store]{.quote file="Cargo.toml"}".

::: {.stanza #lst:reach}
```{.nix .roles file="nix/dependency-graph/lib.nix" start="succ = n:" end=") unreachableRules;"}
```

::: caption
`nix/dependency-graph/lib.nix`: `reachable` iterates until the set stops
growing; `pathViolations` keeps the reached crates whose kind a rule names.
:::
:::

M6 adds [sismatic-store]{.role-crate} → [sismatic-translate]{.role-target}
together with an exception for it. The matrix then passes, and the rule
`unreachable` fails with [9]{.value of="M6:paths"} paths, one per pair of a
request-side crate that reaches `sismatic-store` and a crate of
`sismatic-translate`'s closure.

::: think
Compute the closure over `linking` edges only, because a dev-dependency never
reaches a dependent's build; a test of `sismatic-http-api` may use
`sismatic-store-memory` without opening a path.
:::

## Stable dependencies [F]{.badge} {#el:sdp}

::: tldr
An edge must point toward a crate whose instability `I`{.role-instab} is no
higher than its own.
:::

`ce`{.role-instab} counts the internal crates a crate depends on;
`ca`{.role-instab} counts those that depend on it. The element is flexible:
the current matrix admits no edge that breaks it, and of the
[182]{.value of="ordered-pairs"} ordered pairs of crates,
[20]{.value of="sdp-breaking-additions"} acyclic single-edge additions would
break it if they were allowed (@sec:algebra).

::: {.stanza #lst:sdp}
```{.nix .roles file="nix/dependency-graph/lib.nix" start="# Principle: instability I" end="unstableEdges = builtins.filter"}
```

::: caption
`nix/dependency-graph/lib.nix`: `atLeastAsUnstable`{.role-instab} compares
two fractions without dividing.
:::
:::

::: {.stanza #lst:m6b}
```{.out evidence="M6b" tint-crate='«sismatic-core» (I' tint-target='-> «sismatic-store-memory»'}
```

::: caption
The message of M6b.
:::
:::

::: think
Cross-multiply so that integer arithmetic decides every verdict:
$I(a) \ge I(b)$ iff $C_{e,a}(C_{e,b}+C_{a,b}) \ge C_{e,b}(C_{e,a}+C_{a,a})$,
with no rounding at 0.67.
:::

## Port allow-lists and `clippy.toml` [A]{.badge} {#el:ports}

::: tldr
`port-users`{.role-port} names the store ports each worker and the request
side may hold; the check derives each crate's
`disallowed-types`{.role-port} list from it, and clippy rejects any other
port by path.
:::

Crate edges cannot separate `sismatic-sync` from `WriteDrain`{.role-port},
because both of its ports live in `sismatic-store` next to
`WriteDrain`{.role-port}. The element is advanced: it needs a second tool
(clippy) and a generated file per crate, and a workspace with one port per
crate does not need it.

::: {.stanza #lst:ports}
```{.nix .roles file="nix/dependency-graph/lib.nix" start="# Principle: interface segregation" before="clippyFile = c:"}
```

::: caption
`nix/dependency-graph/lib.nix`: `expectedDenied` is the complement of the
crate's allow-list in the set of all port paths.
:::
:::

::: {.stanza #lst:clippytoml}
```{.toml .roles file="crates/sismatic-sync/clippy.toml"}
```

::: caption
`crates/sismatic-sync/clippy.toml`, the file the rule `clippy` compares and
clippy reads. The entry for `sismatic_store::outbox::WriteDrain`{.role-port} is the one
M9 hits.
:::
:::

::: {.stanza .drawn #lst:anatomy-clippy}
```{.out evidence="M9" tint-port='«&dyn sismatic_store::outbox::WriteDrain»' frame='error:|note:'}
```

::: leaders
- `«&dyn sismatic_store::outbox::WriteDrain»` is the `path` of an entry in `crates/sismatic-sync/clippy.toml` (@lst:clippytoml)
- `«note:»` is the `reason` the check wrote into that entry (`clippyBlock`, line []{.src-line file="nix/dependency-graph/lib.nix" start="clippyBlock ="})
:::

::: caption
Clippy's error for M9, a probe function in `sismatic-sync` that names
`WriteDrain`{.role-port}. The path carries the port tint and leads to the
`clippy.toml` entry; the note leads to the reason the check wrote. Gray
frames mark fixed text of clippy.
:::
:::

::: {.generated of="clippy-probe" #tbl:probe}
::: caption
What `clippy::disallowed_types` reports, run by the docs build with clippy
[]{.value of="clippy-version"} on a workspace of three crates (`ports`,
`consumer`, `control`) under `docs/units/architecture/evidence/clippy-probe`.
The `impl` row implements the port and calls nothing; the two silent call
forms need the concrete adapter, which the kind matrix lets only the root and
tests name.
:::
:::

The metadata lists both the trait and its `Dyn` alias for each port
(`Cargo.toml`, lines
[]{.src-line file="Cargo.toml" start="[workspace.metadata.architecture.ports]" end="sismatic_store::outbox::DynReconcile"}),
because clippy reports the alias only when the alias itself is listed
(@tbl:probe). M7 grants `WriteDrain`{.role-port} to `sismatic-sync` in the
metadata and leaves `clippy.toml` unchanged; the rule `clippy` fails, lists
`DynWriteDrain`{.quote of="M7"} and `WriteDrain`{.quote of="M7"} under
`extra:`{.quote of="M7"}, and prints the
[14]{.value of="M7:block-entries"}-entry block to paste.

::: think
Generate the deny list as a complement, so that a port added under
`ports` later is denied to every crate that does not name it in
`port-users`{.role-port}, and the check asks for each `clippy.toml` edit.
:::

## In-process ports [A]{.badge} {#el:inprocess}

::: tldr
Some ports answer from the server's memory instead of from the store, and the
metadata names them so that moving the request side into a second process
has a listed cost.
:::

Under `in-process-ports`, `Cargo.toml` lists the paths
[sismatic_http_api::config::LiveConfig, sismatic_store::status::DeviceStatus]{.value .code of="in-process-ports"};
the rule `in-process-ports` verifies only that each path starts with a
member's name. The element is advanced and documentary: no
other rule reads it, and a deployment with one process never needs it.

::: think
Record a coupling that no edge shows: `RegistryStatus` reads
`sismatic-core`'s live `Registry`, so its port is in-process although the
trait lives in `sismatic-store`.
:::

## Third-party bans [F]{.badge} {#el:deny}

::: tldr
cargo-deny confines some external crates to the workspace crates allowed to
depend on them directly, and pins `actix-web` to an empty feature set.
:::

The dependency-graph check sees only workspace members; `deny.toml` (lines
[]{.src-line file="deny.toml" start="Third-party confinement" end="the clock is read by the device side"})
applies the same idea to
[pyo3, russh, actix-web, scalar_api_reference, uuid, chrono]{.value of="deny-banned-crates"}.
`all-features = true`
(line []{.src-line file="deny.toml" start="all-features = true"}) puts
`pyo3` into the graph cargo-deny checks; without it the `pyo3` ban would have
no crate to judge. The element is flexible: it is borrowed
(cargo-deny []{.value of="cargo-deny-version"}), and a workspace whose
external crates are used by every crate needs none of it.

::: {.stanza #lst:deny}
```{.out evidence="M10"}
```

```{.out evidence="M11"}
```

::: caption
The messages of M10 and M11 from cargo-deny, each cut after its first span.
:::
:::

::: {.pitfall title="Pitfall: an edge that exists only for another target"}
cargo-deny checks every target, so `russh-util`, which declares `chrono` only
under `cfg(target_arch = "wasm32")`, is a direct parent of `chrono` to
cargo-deny and is listed as a wrapper
(`deny.toml`, line []{.src-line file="deny.toml" start="\"russh-util\","}).
:::

::: think
List every direct dependent in `wrappers`, third-party ones such as
`pyo3-log` included, because cargo-deny judges the direct parent of the
banned crate (@lst:w5d shows its warning for a parent that is missing).
:::
