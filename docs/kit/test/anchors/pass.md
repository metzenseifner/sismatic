---
title: Anchor test
---

Whole file:

```{.nix file="sample.nix"}
```

From start to end, tokens once each:

```{.nix file="sample.nix" start="# Section one." end="beta =" tint-kind="«alpha» = 1" frame="beta"}
```

From start to before, blank lines dropped:

```{.nix file="sample.nix" start="# Section two." before="# Section three."}
```

One line: []{.src-line file="sample.nix" start="beta ="}; a range:
[]{.src-line file="sample.nix" start="# Section two." end="delta"}; a quote
[gamma = [ "x" ]]{.quote file="sample.nix"} and ``delta = [ "x" ];``{.quote file="sample.nix"}.
