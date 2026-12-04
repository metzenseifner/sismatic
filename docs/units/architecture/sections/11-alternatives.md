# Alternatives and how to decide {#sec:alternatives}

::: tldr
Six other mechanisms can forbid a dependency; they differ in what they can
name (crates, items, kinds, paths) and in where the rule lives. @fig:decide
picks one per constraint, and @tbl:alts weighs them.
:::

![Which mechanism to use for a new dependency constraint. Questions in black
frames; answers in slate frames.](figures/decide.tex){#fig:decide}

| Option | Built-in, borrowed, roll-your-own | Advantages | Disadvantages |
|--------------------|------------------|------------------------------|------------------------------|
| kind matrix in Nix (this unit) | roll-your-own on `nixpkgs.lib` | one config entry per kind covers present and future crates; paths and stability checked; the message names the fix | runs only in `nix flake check`; [499]{.value of="lines:nix/dependency-graph"} lines of Nix to maintain |
| cargo-deny `wrappers` per workspace crate | borrowed (cargo-deny []{.value of="cargo-deny-version"}) | no new code; runs where cargo-deny already runs (run W5d) | one entry per banned crate, so a new crate needs new entries; no kinds, no paths; the message names neither kind nor allowed list |
| `cargo tree -i` script | built-in (Cargo) | answers "is there a path" in one line | output is text for humans ("did not match any packages" means "no path"); a rule per pair |
| Rust test over `cargo metadata` | borrowed (`cargo_metadata` or `guppy`) | runs under `cargo test`; typed graph | a crate that exists only to test the workspace; still needs the kinds written down |
| `cargo-modules`, `cargo-depgraph` | borrowed | draws the graph | reports, does not fail a build |
| one store crate per model | built-in (crate boundaries) | ports separated by Cargo itself; no `clippy.toml` | 2 to 3 more crates; shared policy (`admit`, `reconcile`) needs a home |
| review only | -- | no tooling | nothing fails when an edge crosses a side; a reviewer has to notice it |

: Alternatives to the dependency-graph check, each marked as built-in,
borrowed or roll-your-own. {#tbl:alts}

#### Coupling, maintenance, DRY and KISS {.unnumbered}

The kind matrix keeps the rule in one place, so adding a worker is one string
in a `crates` list (@sec:worked); that is the DRY side, paid for with the
Nix of `nix/dependency-graph`. A cargo-deny ban per crate keeps the tooling at
zero lines of new code; that is the KISS side, paid for with one entry per
banned crate and per new dependent. The generated `clippy.toml` files
duplicate the metadata on purpose, because clippy reads only its own file,
and the rule `clippy` fails when the copy drifts (M7). The check couples the
build to the metadata format: renaming a key such as
`may-depend-on`{.role-allowed} means editing `lib.nix` and `Cargo.toml`
together.

| If you prefer | choose |
|------------------------------------------|------------------------------|
| no new code, and a few forbidden edges, each between two named crates | cargo-deny `wrappers` |
| rules over groups of crates and over paths | the kind matrix |
| Cargo to enforce a port boundary | one crate per port group |
| rules checked by `cargo test` on a machine without Nix | a Rust test over `cargo metadata` |
| a picture for review | `cargo-modules` or `cargo-depgraph` |

: Preferences and the option each one points to. {#tbl:prefer}

::: think
Choose by what the rule must name: an item (clippy), a crate (cargo-deny), a
group of crates or a path (the kind matrix); @fig:decide asks those questions
in that order.
:::
