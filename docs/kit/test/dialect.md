---
title: Kit dialect test
tag: docs/kit
provenance: the kit's own test document
roles:
  - key: crate
    tint: tBlue
    token: from
    meaning: "the crate that depends: the source of an edge"
    words: []
  - key: allowed
    tint: tGreen
    token: may-depend-on
    meaning: the kinds a kind may depend on, one row of $M$
    words: [may-depend-on, dev-may-depend-on, allowedKinds]
raw-latex:
  - the test of the raw-LaTeX count
---

# Every construct {#sec:every}

::: tldr
A summary naming [may-depend-on]{.role-allowed} and []{.role-crate}.
:::

A paragraph with `may-depend-on`{.role-allowed}, adjacent spans `{ `
`from`{.role-crate} `, … }`, a badge [N]{.badge}, a citation [282]{.cite},
a line []{.src-line file="Cargo.toml" start="[workspace.metadata.architecture]"},
a value []{.value of="internal-edges"}, and references @lst:inbound, @lst:drawn, @tbl:instab,
@tbl:sizes, @fig:tree, @sec:every and @prop:fixed.
A raw use: `\allowbreak`{=latex}.

::: {.stanza #lst:inbound}
```{.toml .roles file="Cargo.toml" start="[workspace.metadata.architecture.kinds.inbound]" end="dev-may-depend-on"}
```

```{.toml file="Cargo.toml" start="[[workspace.metadata.architecture.exceptions]]" end="reason" gap="kinds worker to root" tint-crate='«from» = "sismatic-cli"'}
```

::: caption
The inbound kind and the exception, in `Cargo.toml`.
:::
:::

::: {.stanza #lst:m1}
```{.out evidence="F1"}
```

::: caption
What the check prints for F1.
:::
:::

::: {.stanza .drawn #lst:drawn}
```{.out evidence="M1" tint-crate="«sismatic-http-api» ->" frame="Either remove|kind, or, when"}
```

::: leaders
- `-> «sismatic-core»` is `showEdge e`, line []{.src-line file="nix/dependency-graph/lib.nix" start="showEdge = e:"}
- `may-depend-on` is fixed text
:::

::: braces
- `allowedKinds e` is `[ "ports" "contract" ]`
:::

::: caption
A drawn stanza.
:::
:::

::: {.generated of="instability" #tbl:instab}
::: caption
A generated table.
:::
:::

The graph has [31]{.value of="internal-edges"} internal edges.

| Name | Size |
|------|------|
| a    | 1    |

: Two columns. {#tbl:sizes}

![A tree.](figures/tree.tex){#fig:tree}

::: keyidea
One idea.
:::

::: think
How to think about `allowedKinds`{.role-allowed}.
:::

::: {.pitfall title="Pitfall: a trap"}
A trap.
:::

::: {.proposition #prop:fixed title="The fixed point is reached"}
A claim.
:::

::: proof
A proof.
:::

# Appendix {.appendix}

Untinted code after the appendix heading is not reported: `may-depend-on`.

::: answers
1. An answer.
:::
