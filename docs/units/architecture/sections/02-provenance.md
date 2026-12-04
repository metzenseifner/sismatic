# Ours, or adopted {#sec:provenance}

::: tldr
The table `[workspace.metadata]`, the dependency tables, clippy's
`disallowed-types`{.role-port} and cargo-deny's `wrappers` are ecosystem
conventions with documented meanings. Everything under
`[workspace.metadata.architecture]`, the word *kind* for a class of crates,
and `nix/dependency-graph` are this project's own.
:::

A reader can trust an ecosystem convention to behave as its owner documents
it, while a project convention means only what this repository says.
@tbl:adopted lists the conventions the check adopts, each with its owner and
the source that defines it; @tbl:ours lists the ones this project defines.

| Convention | Owner | What the owner defines, and the source |
|------------------------------|----------|------------------------------------------------|
| `[dependencies]`, `[dev-dependencies]`{.role-opt}, `[build-dependencies]`, `[target.<cfg>.dependencies]`, `package = "..."`, `optional = true`, `workspace = true` | Cargo | the dependency tables and their keys (*The Cargo Book*, "Specifying Dependencies") |
| `[workspace.metadata]` | Cargo | "ignored by Cargo and will not be warned about. This section can be used for tools that would like to store workspace configuration in `Cargo.toml`" (*The Cargo Book*, "Workspaces", "The metadata table") |
| dependency kind `normal`, `dev`, `build` | Cargo | "The dependency kind. "dev", "build", or null for a normal dependency" (`cargo metadata` output format) |
| target kind `lib`, `bin`, `proc-macro`, … | Cargo | "Array of target kinds" of each build target (`cargo metadata` output format) |
| `clippy.toml`, `disallowed-types`{.role-port} with `path` and `reason`, lint `clippy::disallowed_types` | Clippy | "Denies the configured types in clippy.toml"; the file is found in `CLIPPY_CONF_DIR`, else in `CARGO_MANIFEST_DIR`, then by walking up (Clippy lint list; Clippy book, "Configuring Clippy") |
| `#[expect(lint, reason = "...")]` | Rust | a lint attribute that silences one lint on one item and warns when nothing was silenced (*The Rust Reference*, "Diagnostic attributes") |
| `deny.toml`, `[bans] deny = [{ crate, wrappers, reason }]`, `[[bans.features]] exact` | cargo-deny | `wrappers` "allows specific crates to have a direct dependency on the banned crate" (cargo-deny book, "bans" configuration) |
| `checks.<system>.<name>`, `nix flake check`, `nix log` | Nix | flake outputs that `nix flake check` evaluates and builds (Nix manual, "nix flake check") |
| `builtins.fromTOML`, `builtins.readFile`, `assert`, `throw` | Nix language | built-ins and the assert expression (Nix manual, "Built-ins", "Language") |
| `lib.assertMsg`, `lib.all`, `lib.unique`, `lib.subtractLists`, `pkgs.runCommand` | nixpkgs | library functions; [assertMsg = pred: msg: pred \|\| throw msg]{.quote of="nixpkgs-assertmsg"} (`lib/asserts.nix`) |
| `craneLib.cargoClippy`, `craneLib.cargoDeny`, `filterCargoSources` | crane ([]{.value of="crane-rev"}) | the derivations behind `checks.<system>.clippy` and `.deny`; the source filter keeps every file ending in `.toml` (`lib/filterCargoSources.nix`) |
| instability, stable dependencies; ports and adapters; outbox | literature | Martin (2002); Cockburn (2005); Richardson (@tbl:principles) |

: Ecosystem conventions the check adopts. Quotations are verbatim from the
named source, retrieved 2026-12-03 from doc.rust-lang.org,
rust-lang.github.io/rust-clippy, the cargo-deny repository, and the crane and
nixpkgs sources pinned in `flake.lock`. {#tbl:adopted}

| Convention | Defined in | Meaning |
|------------------------------|----------------|------------------------------------------------|
| the key `architecture` under `[workspace.metadata]`, and every key below it: `kinds`, `crates`, `may-depend-on`{.role-allowed}, `dev-may-depend-on`{.role-allowed}, `exceptions`{.role-opt}, `unreachable`, `ports`, `port-users`{.role-port}, `in-process-ports` | `Cargo.toml`, lines []{.src-line file="Cargo.toml" start="The workspace's architecture" end="sismatic_http_api::config::LiveConfig"} | the schema of @sec:mechanics; no tool other than our check reads it |
| *kind*, a class of crates, and the [10]{.value of="kinds"} kind names (`contract` … `root`) | `Cargo.toml`, lines []{.src-line file="Cargo.toml" start="# The wire contract: serde DTOs" end='"worker",'} | ours; unrelated to Cargo's dependency kind and target kind |
| `nix/dependency-graph` and the flake output `checks.<system>.dependency-graph` | `flake.nix`, line []{.src-line file="flake.nix" start="dependency-graph = import ./nix/dependency-graph"} | roll-your-own, [479]{.value of="lines:nix/dependency-graph/lib.nix"} lines of rules and [20]{.value of="lines:nix/dependency-graph/default.nix"} of verdict on `nixpkgs.lib` |
| *edge*, *internal*, *linking* | `lib.nix`, lines []{.src-line file="nix/dependency-graph/lib.nix" start="# Think: an optional dependency counts as an edge." end="showEdge = e:"} | our names for Cargo's dependency entries; *linking* is an internal edge whose Cargo dependency kind is not `dev` |
| the entries of the three `clippy.toml` files, and their header comment | printed by `lib.nix`, lines []{.src-line file="nix/dependency-graph/lib.nix" start="clippyBlock =" end='+ "]";'} | a generated copy of `port-users`{.role-port}; the file format is Clippy's |
| the bans in `deny.toml` | `deny.toml` | the entries are ours; their format and semantics are cargo-deny's |
| the port traits, each with an `Arc<dyn …>` alias such as `DynWriteDrain`{.role-port} | `crates/sismatic-store/src` | ours; "port" is Cockburn's term |
| *projection writer*, *intent*, *observation* | `crates/sismatic-store/src/lib.rs` | our names for the two models of the store |

: Conventions this project defines. Each one means only what the named file
says. {#tbl:ours}

::: {.pitfall title="Pitfall: three meanings of “kind”"}
`lib.nix` uses *kind* in two senses that come from different owners:
`kindOf e.from`{.role-kind} is our class of a crate, and `e.kind` in
`tablesOf` is Cargo's dependency kind (`normal`, `dev`, `build`). Cargo has a
third, the target kind (`lib`, `bin`, `proc-macro`), which the check never
reads.
:::

::: think
Before changing a convention, find its row: a row of @tbl:adopted changes
only when its owner changes it, and a row of @tbl:ours changes with a commit
to this repository.
:::
