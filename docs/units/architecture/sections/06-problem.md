# The problem: a hub that two sides must reach only through its ports {#sec:problem}

::: tldr
The store (`sismatic-store`) is the only meeting point of the request side and
the device side. The kinds keep the two sides from depending on each other,
and the split of the store's ports keeps each side from holding more of the
store than it uses.
:::

The store holds two models: observations, which `sismatic-sync` writes from
polls, and intents, which `sismatic-http-api` appends and
`sismatic-intent-relay` drains per device. Because a request reaches a device
only as a queued intent, the load on a device follows the poll schedule and
the drain rate, and a group write is admitted across every member in one
critical section (`sismatic-store-memory/src/outbox.rs`,
`async fn submit(&self, s: Submission)`{.quote file="crates/sismatic-store-memory/src/outbox.rs"}).
@fig:kinds draws that shape as the kinds and the relation $M$ between them.

::: {.generated of="kinds" #fig:kinds}
::: caption
The [11]{.value of="kinds"} kinds of `Cargo.toml`, each framed in the kind
hue with its crates below. Solid green arrows are pairs of $M$
(`may-depend-on`{.role-allowed}); dashed gray arrows are
`dev-may-depend-on`{.role-allowed} pairs and the exceptions. A loop is a kind
that lists itself, such as `domain`, which lets `sismatic-core` use
`sismatic-catalog-macros`.
:::
:::

## Two holders, two ports

::: tldr
The relay drains the queue; the poll loop only folds what a device reports
into the desired state. Each holds a port with the methods it needs and no
other.
:::

::: {.stanza #lst:reconcile}
```{.rust .roles file="crates/sismatic-store/src/outbox.rs" start="/// Draining the queue." end="pub trait WriteDrain: Send + Sync {"}
```

```{.rust .roles file="crates/sismatic-store/src/outbox.rs" start="async fn claim_next(" end=") -> Result<Option<Claim>, WriteError>;" gap="doc comment of `claim_next`"}
```

```{.rust .roles file="crates/sismatic-store/src/outbox.rs" start="async fn settle(&self, id: WriteId" gap="doc comment of `settle`"}
```

```{.rust .roles file="crates/sismatic-store/src/outbox.rs" start="async fn in_flight(&self, device: DeviceId)" before="/// Folding what a device reported" gap="doc comment of `in_flight`"}
```

```{.rust .roles file="crates/sismatic-store/src/outbox.rs" start="/// Folding what a device reported" before="/// An [`Intent`] with its payload stripped."}
```

::: caption
`crates/sismatic-store/src/outbox.rs`: the ports `WriteDrain`{.role-port}
and `Reconcile`{.role-port}, doc comments of `WriteDrain`{.role-port}'s
methods folded. The doc comment of `Reconcile`{.role-port} states why it is a
port of its own.
:::
:::

::: {.stanza #lst:field}
```{.rust .roles file="crates/sismatic-sync/src/driver.rs" start="pub reconciler: Option<"}
```

::: caption
`crates/sismatic-sync/src/driver.rs`: the field through which the poll loop
reaches the outbox.
:::
:::

The field's type admits two methods, `fencing_token` and `reconcile`, and
`crates/sismatic-sync/clippy.toml` denies `WriteDrain`{.role-port} by path
(mutation M9, @lst:anatomy-clippy). In set terms,
$\mathrm{caps}(\texttt{sismatic-sync})$ is the methods of `WriteStore`{.role-port}
and `Reconcile`{.role-port}, and `claim_next`, `settle` and `in_flight` are not in it.

::: {.generated of="instability" #tbl:instab}
::: caption
Instability `I`{.role-instab} per crate over normal and build edges, computed
by `lib.nix`; the check prints the same table when it passes (@lst:passing).
:::
:::
