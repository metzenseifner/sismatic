---
title: Anchor failures
---

```{.nix file="sample.nix" start="= ["}
```

```{.nix file="sample.nix" start="# Section one." end="a"}
```

```{.nix file="sample.nix" start="# Section two." before="nothing"}
```

```{.nix file="sample.nix" start="# Nowhere"}
```

```{.nix file="missing.nix"}
```

```{.nix file="sample.nix"}
not empty
```

```{.nix file="sample.nix" start="# Section one." end="beta =" tint-kind="alpha"}
```

[]{.src-line file="sample.nix" start="gamma" end="x"} and
[epsilon]{.quote file="sample.nix"}.
