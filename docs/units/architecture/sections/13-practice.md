# How to do it in practice {#sec:practice}

::: tldr
Change a manifest, run `nix flake check`, and read the third line of any
failure; for a new crate follow the steps of @sec:worked. The pitfalls below
are each shown by a run of the docs build.
:::

#### Quick start, for a change in this workspace {.unnumbered}

1. Edit the `[dependencies]` of a crate.
2. Run `nix flake check`, or
   `nix build .#checks.aarch64-darwin.dependency-graph` for this check alone.
3. On failure, read the kinds and the allowed list (@lst:anatomy, third line)
   and either move the needed code to a crate of an allowed kind or add an
   exception with a reason.
4. When you change `port-users`{.role-port}, copy the block the check prints
   into the named `clippy.toml`, then run
   `cargo clippy --workspace --all-targets -- --deny warnings`.

#### Quick start, for another Cargo workspace with a flake {.unnumbered}

1. Copy `nix/dependency-graph/` (@sec:sources) and import it from `flake.nix`
   as `import ./nix/dependency-graph { inherit lib pkgs; root = ./.; }`.
2. Write `[workspace.metadata.architecture.kinds.<kind>]` entries until the
   message of the rule for kinds lists no member without a kind.
3. Set each `may-depend-on`{.role-allowed} list to the edges that exist, run
   the check, and remove from each list what the architecture should forbid;
   each forbidden edge that remains becomes an exception with a reason, or a
   task.
4. Leave `port-users`{.role-port} empty until the workspace has a crate whose
   traits several other crates hold.

::: {.pitfall title="Pitfall: clippy on one package"}
`cargo clippy -p sismatic-sync -- --deny warnings` fails in `sismatic-core`
with `are never used`{.quote of="P1"} (run P1), because that package
selection builds `sismatic-core` without the feature that uses them; run
clippy with `--workspace`.
:::

::: {.pitfall title="Pitfall: a key after [[bans.features]]"}
In `deny.toml`, every key after a `[[bans.features]]` header belongs to that
table, so a `skip` placed below it fails cargo-deny with
`unexpected keys`{.quote of="P2"} (run P2); the table sits last in `[bans]`
(line []{.src-line file="deny.toml" start="# Last in [bans] because every key after"}).
:::

::: {.pitfall title="Pitfall: a trait denied, its alias not"}
In the probe workspace of @tbl:probe, a parameter of the alias type passes
clippy while only the trait is listed, and clippy reports it once the alias
is listed too; the metadata therefore lists every alias next to its trait.
:::

::: {.pitfall title="Pitfall: a ban that sees nothing"}
`pyo3` is reachable only through the `python` feature of
`sismatic-python-facade`; with `all-features` unset, cargo-deny's graph holds no
`pyo3`, and a change that gives `sisctl-direct` an optional `pyo3`
[passes]{.value of="P4:verdict"} the ban (run P4); with
`all-features = true`, as `deny.toml` sets it, the same change
[fails]{.value of="P4b:verdict"} (run P4b).
:::

::: think
Treat every failure as a question about the architecture before treating it
as a question about the build: the message names the kind pair, and the
answer is a moved module, a new kind, or a written exception.
:::
