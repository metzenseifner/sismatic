# Guiding principles {#sec:principles}

::: tldr
Each rule of the check comes from a named principle; @tbl:principles pairs
each one with its discipline and the code that applies it.
:::

| Principle | Discipline or source | Where it shows |
|------------------------------|------------------------------|--------------------------------------|
| total function $\kappa$: crate → kind | set theory | `lib.nix`, line []{.src-line file="nix/dependency-graph/lib.nix" start="# Principle: every crate has exactly one kind"}; rule `kinds` |
| allowed edges as a relation $M \subseteq K \times K$ | order theory | line []{.src-line file="nix/dependency-graph/lib.nix" start="# Principle: allowed edges are a relation"}; rule `forbidden` |
| transitive closure by fixed-point iteration | order theory (Kleene iteration) | line []{.src-line file="nix/dependency-graph/lib.nix" start="# Principle: transitive closure by fixed-point"}; rule `unreachable` |
| coupling and cohesion | Structured Design (Stevens, Myers, Constantine 1974) | a kind groups crates that change together; edges between kinds are the coupling |
| acyclic dependencies | Martin, *Agile Software Development* (2002) | enforced by Cargo (run C1: `cyclic package dependency`{.quote of="C1"}) |
| stable dependencies, $I = C_e/(C_e+C_a)$ | Martin (2002) | line []{.src-line file="nix/dependency-graph/lib.nix" start="# Principle: stable dependencies (Martin)"}; rule `stability` |
| stable abstractions | Martin (2002) | `sismatic-store` holds traits and pure policy and has $I =$ [0.17]{.value of="I:sismatic-store"}; not asserted |
| interface segregation; role interface | SOLID (Martin); Fowler, bliki "RoleInterface" (2006) | line []{.src-line file="nix/dependency-graph/lib.nix" start="# Principle: interface segregation"}; the `Reconcile`{.role-port} port (@lst:reconcile) |
| command--query separation | Meyer, *Object-Oriented Software Construction* (1988) | `WriteSubmit`{.role-port} commands; `WriteLog`{.role-port} and `ReadStore`{.role-port} query |
| command and query responsibility segregation (CQRS) | Young (2010); Fowler, bliki "CQRS" (2011) | intents (the outbox) and observations (the projection) are two models |
| dependency inversion | Martin (2002) | ports in `sismatic-store`, adapters plugged in by `sismatic-server` |
| Separated Interface, Plugin, Mapper | Fowler, *Patterns of Enterprise Application Architecture* (2002) | `sismatic-store`; `sismatic-store-memory`; `sismatic-translate` |
| Polling Consumer, Event Message, Idempotent Receiver, Splitter, Aggregator, Channel Adapter | Hohpe and Woolf, *Enterprise Integration Patterns* (2003) | relay drain; `Reconcile`{.role-port}; `idempotency_key`; group fan-out at submit; batch rendezvous; `sismatic-sync` and the relay at the device |
| transactional outbox | Richardson, microservices.io, "Transactional outbox" | `WriteSubmit`{.role-port} appends; `WriteDrain`{.role-port} claims and settles |
| anti-corruption layer | Evans, *Domain-Driven Design* (2003) | `sismatic-translate` |
| composition root | Seemann, *Dependency Injection in .NET* (2011) | `sismatic-server/src/lib.rs`, function `run` |

: Principles of the check and of the architecture it protects. Line numbers
without a file name refer to `nix/dependency-graph/lib.nix`. {#tbl:principles}

The `# Principle:` lines of `lib.nix` are lines
[]{.value of="principle-lines:nix/dependency-graph/lib.nix"}. The cited Rust
files carry `// Principle:` lines at `crates/sismatic-store/src/outbox.rs`
[]{.value of="principle-lines:crates/sismatic-store/src/outbox.rs"} and at
`crates/sismatic-sync/src/driver.rs`
[]{.value of="principle-lines:crates/sismatic-sync/src/driver.rs"}.

::: think
Read each rule of the check as a test of one principle: rule `forbidden`
tests the relation $M$, rule `stability` tests the stable-dependencies
inequality. When a new rule has no row in @tbl:principles, name its principle
before writing the rule.
:::
