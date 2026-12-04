---
title: Kit lint test
roles:
  - key: allowed
    tint: tGreen
    token: may-depend-on
    meaning: the kinds a kind may depend on
    words: [may-depend-on, dev-may-depend-on]
raw-latex: []
---

# Violations

::: tdlr
D: a misspelled box.
:::

D: [a term]{.role-nope}, [x]{.tint}, [y]{.src-line line="3"}, and `z`{.rust}.

U: untinted `dev-may-depend-on = []`, while `$may-depend-on` and
`may-depend-onward` are no role words.

```toml
L = "may-depend-on"
```

```{.toml tint-nope="x" lines="1-3"}
D = 1
```

R: `\newpage`{=latex}

D: []{.src-line file="Cargo.toml" start='  x'} is text.

W: the invocation of a check is, of course, colored.

# Appendix {.appendix}

Not reported: `may-depend-on`.
