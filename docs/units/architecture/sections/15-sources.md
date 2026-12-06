# Complete sources {#sec:sources .appendix}

Each source is read from the repository the guide was built from; the line
numbers are the file's own.

## `nix/dependency-graph/lib.nix` {#app:lib}

::: {.stanza #lst:app-lib}
```{.nix .roles file="nix/dependency-graph/lib.nix"}
```

::: caption
`nix/dependency-graph/lib.nix`, complete.
:::
:::

## `nix/dependency-graph/default.nix` {#app:default}

@lst:default shows the file complete.

## `[workspace.metadata.architecture]` {#app:meta}

::: {.stanza #lst:app-meta}
```{.toml .roles file="Cargo.toml" start="The workspace's architecture" end="sismatic_http_api::config::LiveConfig"}
```

::: caption
`Cargo.toml`, the complete metadata.
:::
:::

## The outbox ports {#app:ports}

::: {.stanza #lst:app-ports}
```{.rust .roles file="crates/sismatic-store/src/outbox.rs" start="/// Appending intent. The only write capability" before="/// An [`Intent`] with its payload stripped."}
```

::: caption
`crates/sismatic-store/src/outbox.rs`: the ports `WriteSubmit`{.role-port},
`WriteLog`{.role-port}, `WriteDrain`{.role-port} and `Reconcile`{.role-port},
with the pure `reconcile` between them.
:::
:::
