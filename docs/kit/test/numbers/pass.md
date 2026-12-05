---
title: Numbering test
---

# One {#sec:one}

See @sec:two, @sec:sub, @lst:a, @lst:b, @tbl:t, @fig:f, @prop:p and @sec:app.

::: {.stanza #lst:a}
```text
a
```

::: caption
First.
:::
:::

#### Not numbered {.unnumbered}

| x |
|---|
| 1 |

: A table. {#tbl:t}

# Two {#sec:two}

## Sub {#sec:sub}

::: {.stanza .drawn #lst:b}
```text
b
```

```{.text gap="as in @lst:a"}
c
```

::: caption
Second.
:::
:::

![A figure.](figures/f.tex){#fig:f}

::: {.proposition #prop:p title="A claim"}
Claim.
:::

# Sources {#sec:app .appendix}

## Part {#sec:part}
