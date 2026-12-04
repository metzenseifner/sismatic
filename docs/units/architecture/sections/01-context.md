# Integration context {#sec:context}

::: tldr
Four files hold the rule and two Nix files judge it; @tbl:files shows where
each sits next to `flake.nix` and what reads it.
:::

| Path from `flake.nix` | Contributes | Read by |
|---|---|---|
| `flake.nix` | `checks.<system>.dependency-graph` | `nix flake check` |
| `nix/dependency-graph/default.nix` | the verdict and the passing table | `flake.nix`, line []{.src-line file="flake.nix" start="dependency-graph = import ./nix/dependency-graph"} |
| `nix/dependency-graph/lib.nix` | the graph, the rules and their messages | `default.nix`; the docs build |
| `Cargo.toml`, lines []{.src-line file="Cargo.toml" start="The workspace's architecture" end="sismatic_http_api::config::LiveConfig"} | `kinds`{.role-kind}, `may-depend-on`{.role-allowed}, `port-users`{.role-port}, `exceptions`{.role-opt} | `lib.nix`, line []{.src-line file="nix/dependency-graph/lib.nix" start="rootManifest = builtins.fromTOML"} |
| `crates/*/Cargo.toml` ([12]{.value of="crates"}) | edges [from]{.role-crate} → [to]{.role-target} | `lib.nix`, line []{.src-line file="nix/dependency-graph/lib.nix" start="manifest = builtins.fromTOML"} |
| `crates/*/clippy.toml` ([3]{.value of="clippy-files"}) | [8, 16, 16]{.value of="denied-counts"} denied paths | clippy; `lib.nix`, line []{.src-line file="nix/dependency-graph/lib.nix" start="clippyFile = c:"} |
| `deny.toml`, lines []{.src-line file="deny.toml" start="Third-party confinement" end="the clock is read by the device side"} and []{.src-line file="deny.toml" start="# that table." end="exact = true"} | third-party bans | cargo-deny, `checks.<system>.deny` |

: The files of the check, by path from the directory of `flake.nix`. The
three `clippy.toml` files belong to `sismatic-http-api`, `sismatic-sync` and
`sismatic-intent-relay`, in that order of the denied counts. {#tbl:files}

`flake.nix` imports the check as `checks.<system>.dependency-graph`, next to
`internal-dep-versions`, `deny`, `clippy` and the test suites. The import
passes `root = ./.`, so the rules read the flake's own source tree and nothing
else. Cargo ignores `[workspace.metadata]` (*The Cargo Book*, "The
`[workspace]` section"), so the metadata changes no build. Each `clippy.toml`
sits next to its crate's `Cargo.toml`; clippy reads the file of the crate it
lints (@tbl:probe).

The check is two files. `lib.nix` computes the graph, judges it, and returns
its rules as data: a list of records, each with a name, a verdict and a
message. `default.nix` turns the first failed rule into a failed evaluation and
otherwise builds a derivation that prints the passing table. The split lets
this guide show each rule's message from the same function the check calls
(@sec:mechanics).

Implementation: the check is roll-your-own Nix on `nixpkgs.lib` (borrowed:
`lib.assertMsg`, `lib.unique`, `lib.subtractLists`); the port enforcement is
built into clippy (`clippy::disallowed_types`); the third-party bans are
borrowed from cargo-deny []{.value of="cargo-deny-version"}, the version the
flake pins (`bans.deny` with `wrappers`).

![Data flow of the check. Values and types in frames; each arrow carries the
Nix function that produces the next value, with its line in `lib.nix`. The
brace above groups what the Nix evaluator computes as pure functions; the brace
below groups the two effects, the derivation that prints the table and the
clippy run. Side branches lead to the failure messages.](figures/dataflow.tex){#fig:dataflow}
