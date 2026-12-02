# How the metadata and the check work {#sec:mechanics}

::: tldr
`[workspace.metadata.architecture]` is data that Cargo stores and ignores;
`nix/dependency-graph/lib.nix` is a function that reads that data and every
manifest during Nix evaluation and returns its rules with a verdict each, and
`default.nix` throws the message of the first rule that fails. Clippy never
reads the metadata: the check writes the expected `clippy.toml` content, and
clippy enforces the file.
:::

## The metadata: a schema of our own inside a Cargo table

::: tldr
The schema has [6]{.value of="schema-keys"} keys under `architecture`;
@tbl:schema gives each key's type, meaning, and the line of `lib.nix` that
reads it.
:::

Cargo parses `Cargo.toml` and skips `[workspace.metadata]` without a warning,
so any key below it is valid TOML that no Cargo command interprets.
`builtins.fromTOML` turns the same text into a Nix attribute set, and
`lib.nix` binds the subtree to `arch` at line
[]{.src-line file="nix/dependency-graph/lib.nix" start="arch = rootManifest.workspace.metadata.architecture;"}.
@lst:fromtoml shows two config entries and the Nix values they become.

::: {.stanza #lst:fromtoml}
```{.toml .roles file="Cargo.toml" start="[workspace.metadata.architecture.kinds.inbound]" before="# The device side"}
```

```{.toml file="Cargo.toml" start="[[workspace.metadata.architecture.exceptions]]" end="reason = \"transitional:" gap="the remaining kinds" tint-crate='«from» = "sismatic-cli"' tint-target='«to» = "sismatic-core"'}
```

```{.out .roles evidence="fromtoml"}
```

::: caption
Two config entries of `Cargo.toml` and their values after
`builtins.fromTOML`, printed as JSON by the docs build.
:::
:::

| Key under `architecture` | TOML type | Meaning | Read at |
|----------------------------|------------------|------------------------------------|------------|
| `kinds.<k>.crates` | array of package names | the members of kind `<k>` | []{.src-line file="nix/dependency-graph/lib.nix" start="}) arch.kinds.${k}.crates"} |
| `kinds.<k>.`\ `may-depend-on`{.role-allowed} | array of kind names | kinds a normal or build edge from `<k>` may target | []{.src-line file="nix/dependency-graph/lib.nix" start="(spec.may-depend-on or [ ]) ++"} |
| `kinds.<k>.`\ `dev-may-depend-on`{.role-allowed} | array of kind names, optional | further kinds a dev edge from `<k>` may target | []{.src-line file="nix/dependency-graph/lib.nix" start="(spec.may-depend-on or [ ]) ++"} |
| `exceptions`{.role-opt} | array of tables `{ from, to, kind, reason }` | single edges admitted beyond the kinds | []{.src-line file="nix/dependency-graph/lib.nix" start="exceptions = arch.exceptions or [ ];"} |
| `unreachable` | array of tables `{ from, to, reason }`, with kind lists | kinds that may reach no kind in `to`, over paths of any length | []{.src-line file="nix/dependency-graph/lib.nix" start="unreachableRules = arch.unreachable"} |
| `ports` | table: port name → [trait path, alias path] | the store's ports | []{.src-line file="nix/dependency-graph/lib.nix" start="ports = arch.ports or"} |
| `port-users`{.role-port} | table: crate → [port names] | the ports a crate may name; the source of its `clippy.toml` | []{.src-line file="nix/dependency-graph/lib.nix" start="portUsers = arch.port-users"} |
| `in-process-ports` | table: Rust path → reason | documentation of the ports served from process memory | []{.src-line file="nix/dependency-graph/lib.nix" start="lib.attrNames (arch.in-process-ports"} |

: The schema of `[workspace.metadata.architecture]`. All of it is ours
(@tbl:ours); the line numbers are in `nix/dependency-graph/lib.nix`. The keys
under `architecture` are, by `builtins.attrNames`,
[exceptions, in-process-ports, kinds, port-users, ports, unreachable]{.value of="schema-key-names"}. {#tbl:schema}

## The rules: one function, evaluated

::: tldr
`lib.nix` is a Nix function of `{ lib, root }` whose result is data: the graph
values and a list of [8]{.value of="rules"} rules, each a record with a name,
a verdict `ok` and a `message`. `default.nix` asserts the rules in order and,
when all hold, returns a derivation that prints the table.
:::

`flake.nix` calls `default.nix` with the flake's own source as `root`, and
`nix flake check` evaluates the result as
`checks.aarch64-darwin.dependency-graph`. The `let` block of `lib.nix` only
names values; Nix evaluates a value when something needs it, so the work
happens when `default.nix` asks a rule for its verdict. @tbl:phases lists the
phases in the order the file defines them.

| Starts at | Phase | What it does | Value it yields |
|----------|------------|------------------------------------------|----------------------------|
| []{.src-line file="nix/dependency-graph/lib.nix" start="------ input"} | input | reads the root manifest and each member's manifest with `builtins.readFile` and `builtins.fromTOML` | `arch`; `members`, a list of `{ dir, manifest, name }` |
| []{.src-line file="nix/dependency-graph/lib.nix" start="------ edges"} | edges | flattens `[dependencies]`, `[dev-dependencies]`{.role-opt}, `[build-dependencies]` and their `[target.*]` copies into records, then keeps the internal ones | `edges`, `internal` ([31]{.value of="internal-edges"} edges), `linking` |
| []{.src-line file="nix/dependency-graph/lib.nix" start="------ kinds"} | kinds | inverts the `crates` lists into `kindOf`{.role-kind} and collects members with zero or several kinds | `kindOf`{.role-kind}, `unkinded`, `multiKinded` |
| []{.src-line file="nix/dependency-graph/lib.nix" start="------ the matrix"} | matrix | judges each internal edge against `allowedKinds`{.role-allowed} and `isException`{.role-opt} | `forbidden`, `staleExceptions` |
| []{.src-line file="nix/dependency-graph/lib.nix" start="------ reachability"} | reachability | closes `linking` transitively and applies each `unreachable` rule | `pathViolations` |
| []{.src-line file="nix/dependency-graph/lib.nix" start="------ stability"} | stability | counts `ce`{.role-instab} and `ca`{.role-instab}, compares each linking pair, renders the table | `unstableEdges`, `table` |
| []{.src-line file="nix/dependency-graph/lib.nix" start="------ ports"} | ports | derives each crate's expected deny list and reads its `clippy.toml` | `clippyMismatches` |
| []{.src-line file="nix/dependency-graph/lib.nix" start="------ in-process ports"} | in-process ports | checks that each listed path names a member | `strangerInProcess` |
| []{.src-line file="nix/dependency-graph/lib.nix" start="------ messages"} | messages | one function per rule from its violations to its text | `messages` |
| []{.src-line file="nix/dependency-graph/lib.nix" start="------ rules"} | rules | pairs each verdict with its message, in report order | `rules`, `failures` |

: The phases of `nix/dependency-graph/lib.nix`, in file order. Every phase is
a pure function of the files that phase "input" reads. {#tbl:phases}

::: {.stanza #lst:default}
```{.nix file="nix/dependency-graph/default.nix"}
```

::: caption
`nix/dependency-graph/default.nix`, complete: the whole verdict.
:::
:::

#### How a rule fails {.unnumbered}

`lib.all` walks the rules in order and stops at the first one whose predicate
is false. `lib.assertMsg pred msg` is `pred || throw msg`, so that rule
throws its message, and the throw aborts the evaluation of the whole flake
output. The assert stands before `pkgs.runCommand`, so the failure happens
before Nix creates any derivation, and later rules are not judged: a change
that breaks two rules shows the first one, and the second after the first is
fixed. The manifest reader of `lib.nix` replaces `cargo metadata`, which the
evaluator cannot run; the docs build runs `cargo metadata` on the same tree
and finds [31]{.value of="cargo-metadata-internal-edges"} internal edges, the
same set as `lib.nix`.

#### How a run passes {.unnumbered}

When every rule holds, the value is
`pkgs.runCommand "dependency-graph-ok" { } script`, a derivation whose script
prints `messages.passed`: the edge count and the table (@lst:passing). The
script text embeds the table, so a change to any manifest that changes a
number changes the derivation and rebuilds it; `nix log` shows the last
build's output.

#### Why the rules are data {.unnumbered}

A message that only exists inside an `assert` can be read only by breaking
the build. Because `lib.nix` returns `messages`, one function per rule, the
docs build imports the same file on changed copies of the manifests and
prints what the check prints; every failure message in this unit is produced
that way, so none can drift from the check.

## Where clippy comes in {#sec:clippyrel}

::: tldr
The check and clippy never call each other; each `clippy.toml` is the
hand-off, and the `clippy` rule of `lib.nix` keeps it equal to the metadata.
:::

| File | Written by | Read by |
|------------------------|------------------------------|------------------------------|
| `Cargo.toml`, `port-users`{.role-port} | a person | `lib.nix`, line []{.src-line file="nix/dependency-graph/lib.nix" start="portUsers = arch.port-users"} |
| `crates/<crate>/clippy.toml` | a person, pasting the block the check prints (`clippyBlock`, line []{.src-line file="nix/dependency-graph/lib.nix" start="clippyBlock ="}) | clippy, during `checks.<system>.clippy` (`flake.nix`, line []{.src-line file="flake.nix" start="clippy = craneLib.cargoClippy"}) and `cargo clippy`; `lib.nix` (`actualDenied`), for comparison only |
| Rust source of `<crate>` | a person | clippy, through the lint `clippy::disallowed_types` |

: The hand-off between the check and clippy. {#tbl:handoff}

`lib.nix` reads `clippy.toml` as TOML and compares its `path` entries with
the complement of the crate's allow-list; it runs no Rust tool. Clippy reads
the `clippy.toml` in the directory of the crate it lints
(`CARGO_MANIFEST_DIR`) and, when there is none, walks up the tree; the
repository has no root `clippy.toml`, so the crates without a file of their
own get no denied types. `checks.<system>.clippy` sees the files, because
crane's `filterCargoSources` keeps every file ending in `.toml`. M7 breaks the
copy (the `clippy` rule fails), and M9 breaks the code (clippy fails);
@tbl:mutations lists both.

::: think
Ask which file a failure names: a message from `nix/dependency-graph` asks for
an edit to `Cargo.toml` or a `clippy.toml`, and a message from clippy asks for
an edit to Rust source.
:::
