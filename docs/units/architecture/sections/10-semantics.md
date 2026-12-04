# Explicit semantics {#sec:semantics}

::: tldr
An exception appends one edge to what the matrix allows and lifts no other
rule; a dev edge gets the union of two lists; an optional or build edge is
judged as a normal one. @tbl:semantics gives the run for each case.
:::

The metadata has a default form (the matrix row of a kind) and an explicit
form (an exception for one edge). The explicit form appends: `allowed` joins
the two with `||`, so an exception can admit an edge the matrix rejects and
can never reject an edge the matrix admits. It lifts no other rule:
reachability and stability read `linking`, which an exception does not
change, so M6 and M6b fail after their exceptions admit the edge. The reason
is that an exception records a decision about one dependency, while a
reachability rule records a decision about a whole side of the architecture.

| Case | Verdict, with the text the check prints | Run |
|------------------------------|------------------------------------------|------|
| exception for an edge the matrix rejects | passes the matrix; the other rules still apply | M6, M6b |
| exception with no edge behind it | fails the rule for stale exceptions, "[no manifest uses any more]{.quote of="M4"}" | M4 |
| dev edge to a kind in `dev-may-depend-on`{.role-allowed} | passes (`sismatic-http-api` → `sismatic-store-memory`) | M0 |
| dev edge to a kind in neither list | fails; "[(dev)]{.quote of="B2"}" after the edge, and the list shows the union "[ports, contract, store-adapter]{.quote of="B2"}" | B2 |
| build edge | judged with `may-depend-on`{.role-allowed} alone; "[(build)]{.quote of="B1"}" after the edge | B1 |
| `optional = true` | counts as an edge | M8 |
| dev-dependency of a crate on itself (`sismatic-core` enables its own `testing` feature) | not an edge (`internal` drops it); the count stays at [31]{.value of="internal-edges"} | M0 |
| kind with an empty `may-depend-on`{.role-allowed} list | "[may depend on: (no other workspace crate)]{.quote of="M2"}" | M2 |

: The semantics of each form, each with the run that shows it. B1 adds
`sismatic-core` under `[build-dependencies]` of `sismatic-http-api`; B2 adds
it under `[dev-dependencies]`{.role-opt}. {#tbl:semantics}

::: {.stanza #lst:b1b2}
```{.out evidence="B1" tint-crate='«sismatic-http-api» ->' tint-target='-> «sismatic-core»' tint-allowed='may depend on: «ports, contract»'}
```

```{.out evidence="B2" tint-crate='«sismatic-http-api» ->' tint-target='-> «sismatic-core»' tint-allowed='may depend on: «ports, contract, store-adapter»'}
```

::: caption
The messages of B1 and B2: the edge kind in parentheses, and for the dev
edge the union of both lists.
:::
:::

::: think
Ask of every new metadata key whether it appends to a default or replaces it,
and write the answer into the key's comment; the comment above
`exceptions`{.role-opt} in `Cargo.toml` (line
[]{.src-line file="Cargo.toml" start="# Edges the kinds do not allow, each with its reason."})
does that for exceptions.
:::
