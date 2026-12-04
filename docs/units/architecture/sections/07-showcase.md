# One edge, judged {#sec:showcase}

::: tldr
The edge [sismatic-http-api]{.role-crate} → [sismatic-core]{.role-target}
(mutation M1) is forbidden because `domain` is not in the `inbound` row of
the metadata. @lst:showmeta holds that row, @lst:shownix reads it, and
@lst:anatomy is the message the reading produces.
:::

M1 adds `sismatic-core = { workspace = true }` to the `[dependencies]` of
`sismatic-http-api` in a copy of the manifests. The rules of `lib.nix` then
report the edge, and the check fails at evaluation, before any derivation is
built.

::: {.stanza .drawn #lst:showmeta}
```{.toml .roles file="Cargo.toml" start="# The device model and its catalog macro." before="# Pure mappings" tint-kind='kinds.«domain»]|["«domain»"]' tint-target='"«sismatic-core»"'}
```

```{.toml .roles file="Cargo.toml" start="# The request side: answers" before="# The device side" gap="kinds `mapping`, `ports` and `store-adapter`" tint-kind='kinds.«inbound»]|["«store-adapter»"]' tint-crate='"«sismatic-http-api»"' tint-allowed='«["ports", "contract"]»'}
```

::: caption
`Cargo.toml`, the kinds `domain` and `inbound`. Tints mark the roles; braces
name them on their first occurrence; untinted text is the same for every
kind.
:::
:::

::: {.stanza .drawn #lst:shownix}
```{.nix .roles file="nix/dependency-graph/lib.nix" start="exceptions = arch.exceptions or [ ];" end="forbidden = builtins.filter (e: !(allowed e)) internal;" tint-crate='x.«from» ==|== e.«from» &&|kindOf e.«from»}' tint-target='x.«to» ==|== e.«to» &&|kindOf e.«to»)'}
```

::: braces
- `(«allowedKinds e»)` is []{.value .code of="M1:allowedKinds"} for the edge of M1
:::

::: caption
`nix/dependency-graph/lib.nix`, the matrix. Same tints as @lst:showmeta:
each tinted token reads the like-tinted token there. The brace gives the
value of `allowedKinds e`{.role-allowed} for the edge of M1.
:::
:::

::: {.generated of="bindings:M1" #tbl:bindings}
::: caption
Bindings of @lst:shownix for the edge of M1, with the line of
@lst:showmeta each value is read from.
:::
:::

The line
[]{.src-line file="nix/dependency-graph/lib.nix" start="allowed = e: builtins.elem"}
decides the edge: `builtins.elem` of the target's kind in
`allowedKinds e`{.role-allowed} is `false`, and no entry of
`exceptions`{.role-opt} names the edge. `forbidden` collects every edge for
which `allowed` is `false`, and the rule `forbidden` turns a nonempty list
into the message of @lst:anatomy.

::: {.stanza .drawn #lst:anatomy}
```{.out evidence="M1" tint-crate='«sismatic-http-api» ->|«sismatic-http-api» is kind' tint-target='-> «sismatic-core»|«sismatic-core» is kind' tint-kind='kind `«inbound»`,|kind `«domain»`;|; `«inbound»` may' tint-allowed='may depend on: «ports, contract»' frame='error:|Internal dependencies that|->|Either remove the dependency|kind, or, when the edge'}
```

::: leaders
- `«error:»` is the `throw` in `lib.assertMsg` (nixpkgs `lib/asserts.nix`), with the indentation of the evaluator removed
- `Internal dependencies that` is `messages.forbidden`, line []{.src-line file="nix/dependency-graph/lib.nix" start="Internal dependencies that ${where} does not allow:"}
- `-> «sismatic-core»` is `showEdge e`, line []{.src-line file="nix/dependency-graph/lib.nix" start="showEdge = e:"}
- `«sismatic-http-api» is kind` is `e.from`, line []{.src-line file="nix/dependency-graph/lib.nix" start='+ "    ${e.from} is kind'}
- ``kind `«inbound»`,`` is `k = kindOf e.from`{.role-kind}, line []{.src-line file="nix/dependency-graph/lib.nix" start="k = kindOf e.from;"}
- `«sismatic-core» is kind` is `e.to`, line []{.src-line file="nix/dependency-graph/lib.nix" start='+ "    ${e.from} is kind'}
- ``kind `«domain»`;`` is `kindOf e.to`{.role-kind}, line []{.src-line file="nix/dependency-graph/lib.nix" start='+ "    ${e.from} is kind'}
- ``; `«inbound»` may`` is `k`, line []{.src-line file="nix/dependency-graph/lib.nix" start='+ " `${k}` may depend on:'}
- `may depend on: «ports, contract»` is `showKinds (allowedKinds e)`{.role-allowed}, line []{.src-line file="nix/dependency-graph/lib.nix" start='+ " `${k}` may depend on:'}
- `Either remove the dependency` is `messages.forbidden`, line []{.src-line file="nix/dependency-graph/lib.nix" start="Either remove the dependency, move the code it needs"}
:::

::: caption
The message of M1 split into segments. Tinted segments carry a role of
@tbl:bindings; gray-framed segments are fixed text. Each leader names the
expression that wrote the segment, with its line in
`nix/dependency-graph/lib.nix`.
:::
:::

::: think
Read a failure from its third line: the two kinds and the allowed list say
which config entry to change, and `describeForbidden` prints them in that
order.
:::

When every rule holds, `default.nix` builds the derivation that prints
@lst:passing; `nix log` shows it again without a rebuild.

::: {.stanza #lst:passing}
```{.out evidence="M0"}
```

::: caption
What the check prints on the unchanged repository (`messages.passed`).
Columns: crate, kind, $C_e$, $C_a$, `I`{.role-instab}.
:::
:::
