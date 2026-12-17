# Is this idiomatic Rust? {#sec:idiomatic}

::: tldr
The parts are idiomatic: crates and manifests (Cargo), tool configuration in
`[workspace.metadata]` (Cargo), type bans (Clippy), crate bans (cargo-deny).
Their combination into a kind matrix evaluated by Nix is ours: Cargo has no
rule for which workspace crate may depend on which, and the sources below show
no common tool for it.
:::

| Practice | Status in Rust | Evidence |
|------------------------------|--------------------|------------------------------------------------|
| one crate per concern; dependencies declared in each manifest | idiomatic, built-in | a crate can use another only through an entry in its `Cargo.toml` (*The Cargo Book*, "Specifying Dependencies") |
| no cycles between crates | built-in | run C1: Cargo fails with `cyclic package dependency`{.quote of="C1"} |
| tool settings in `[workspace.metadata]` or `[package.metadata]` | idiomatic | the Cargo Book reserves both tables for tools; docs.rs reads `[package.metadata.docs.rs]` (docs.rs, "Metadata for custom builds") |
| forbid a direct dependency between two named crates | borrowed: cargo-deny | `bans.deny` with `wrappers` applies to workspace crates too (runs W5d, D1, D3) |
| a program that checks the dependency graph against a list | practiced, roll-your-own | rustc's own `tidy` (`src/tools/tidy/src/deps.rs`) reads `cargo_metadata` and checks the compiler's third-party crates against `PERMITTED_RUSTC_DEPENDENCIES` in `check_permitted_dependencies`; the `guppy` crate offers queries over the same graph |
| rules over groups of crates (layers) | no built-in, no common Rust tool in these sources | in Python, import-linter has the contract types "Layers", "Forbidden" and "Independence" for modules; the kind matrix is the same idea, written for Cargo crates |
| deny one crate the use of some items of another | borrowed tool, our application | `clippy::disallowed_types` is documented for bans such as `std::collections::BTreeMap`; a per-crate `clippy.toml` applies it per consumer, which Rust visibility (`pub`, `pub(crate)`) cannot do |
| the check written in Nix | unusual | the Rust-native form is a test or `xtask` over `cargo metadata`, as `tidy` does; Nix was chosen because `nix flake check` is this repository's gate (`CLAUDE.md`) and evaluates TOML without compiling anything |

: Each practice of the check and its standing in the Rust ecosystem. Sources
retrieved 2026-12-03: the Cargo Book, docs.rs, the rust-lang/rust repository
(`deps.rs` at commit 24d9ae4), the guppy README, the import-linter
documentation, and the Clippy lint list. crates.io refused automated access,
so crates published there were not surveyed. {#tbl:idiomatic}

## A simpler way: cargo-deny alone {#sec:simpler}

::: tldr
A handful of cargo-deny bans reproduce the direct-edge rules of the current
graph with no new code; they lose the kinds, the dev/normal distinction, the
stability rule and the messages that name the architecture.
:::

Experiment D adds the entries of @lst:denyshape to `deny.toml` in a copy of
the repository and runs cargo-deny's `bans` check. Each entry bans one
workspace crate and lists, as `wrappers`, the crates allowed to depend on it
directly.

::: {.stanza #lst:denyshape}
```{.toml file="docs/units/architecture/evidence/deny-only.toml"}
```

::: caption
`docs/units/architecture/evidence/deny-only.toml`, complete: the bans of
experiment D, which the docs build adds to `deny.toml`.
:::
:::

::: {.generated of="experiment-d" #tbl:simpler}
::: caption
Experiment D: the same changes judged by the bans and by the kind matrix,
each run by the docs build.
:::
:::

D4 passes cargo-deny because `sismatic-http-api` is a wrapper of
`sismatic-store-memory` for its tests, and a `wrappers` list does not separate
a dev-dependency from a normal one. A dependency on any crate without a ban
([sisctl, sisctl-direct, sismatic-api-types, sismatic-catalog-macros, sismatic-client, sismatic-python-facade, sismatic-server, sismatic-store]{.value of="crates-without-ban"})
passes cargo-deny whatever its source. Any crate may depend on a new crate
until someone adds a ban for the new crate; the kind matrix instead fails a
new crate until it has a kind (W1).

::: {.pitfall title="Pitfall: a crate that depends on itself"}
Without `sismatic-core` in its own `wrappers`, the unchanged repository fails
experiment D with
`of banned crate`{.quote of="D0-noself"}
`was not marked as a wrapper`{.quote of="D0-noself"} (run D0-noself):
cargo-deny counts `sismatic-core`'s dev-dependency on itself (it turns on the
`testing` feature) as a direct parent, and the ban passes once
`sismatic-core` lists itself.
:::

::: think
Pick cargo-deny alone while the shape fits in a few bans and every forbidden
edge is a normal edge; pick the kind matrix once tests need adapters that
production code must not name, or once crates are added faster than bans.
Either way, the port rule stays with clippy, because neither cargo-deny nor
the crate graph can see which trait a crate names.
:::
