# The rules as algebra {#sec:algebra}

::: tldr
The check evaluates three formulas over finite sets: a membership test per
edge, a closure test per path, and an inequality per edge. @prop:closure
shows that the closure test can fail only through an exception.
:::

Let $C$ be the [14]{.value of="crates"} workspace crates, $K$ the
[11]{.value of="kinds"} kinds,
$T = \{\mathsf{normal}, \mathsf{dev}, \mathsf{build}\}$ the edge kinds, and
$E \subseteq C \times C \times T$ the internal edges
([34]{.value of="internal-edges"} of them).

| Plain English | Algebra |
|------------------------------------|------------------------------------|
| Every crate has one kind (`lib.nix`, line []{.src-line file="nix/dependency-graph/lib.nix" start="# Principle: every crate has exactly one kind"}). | $\kappa : C \to K$ is a total function: `kindOf`{.role-kind}. |
| A kind lists the kinds it may depend on (`Cargo.toml`, `kinds`). | $M \subseteq K \times K$ from `may-depend-on`{.role-allowed}; $D \subseteq K \times K$ from `dev-may-depend-on`{.role-allowed}. |
| An exception names one edge (`Cargo.toml`, `exceptions`{.role-opt}). | $X \subseteq E$. |
| An edge passes the matrix (line []{.src-line file="nix/dependency-graph/lib.nix" start="allowed = e: builtins.elem"}). | $\mathrm{ok}(a,b,t) \iff (\kappa a,\kappa b) \in M \cup [t=\mathsf{dev}]\,D \;\lor\; (a,b,t) \in X$. |
| Linking edges are the non-dev ones (line []{.src-line file="nix/dependency-graph/lib.nix" start="linking = builtins.filter"}). | $L = \{(a,b) \mid (a,b,t) \in E,\ t \ne \mathsf{dev}\}$. |
| A crate reaches what its linking edges lead to, at any depth (line []{.src-line file="nix/dependency-graph/lib.nix" start="grow ="}). | $\mathrm{reach}(a) = \{b \mid (a,b) \in L^{+}\}$, $L^{+}$ the transitive closure. |
| A rule forbids paths from kinds $F$ to kinds $G$ (`Cargo.toml`, `unreachable`). | $\forall a,b:\ (a,b) \in L^{+} \land \kappa a \in F \Rightarrow \kappa b \notin G$. |
| Instability is outgoing over all internal coupling (line []{.src-line file="nix/dependency-graph/lib.nix" start="ce = n:"}). | $I(c) = \dfrac{C_e(c)}{C_e(c)+C_a(c)}$, $C_e(c) = \lvert\{b \mid (c,b) \in L\}\rvert$, $C_a(c) = \lvert\{a \mid (a,c) \in L\}\rvert$. |
| An edge points toward a crate at least as stable (line []{.src-line file="nix/dependency-graph/lib.nix" start="unstableEdges = builtins.filter"}). | $\forall (a,b) \in L:\ I(a) \ge I(b)$. |

: Each rule of the check in Plain English and in algebra, with the lines of
`lib.nix` that implement it. $[t=\mathsf{dev}]\,D$ is $D$ when
$t = \mathsf{dev}$ and $\emptyset$ otherwise. {#tbl:algebra}

::: {.proposition #prop:closure title="The closure test fails only through an exception"}
Let $M^{+}$ be the transitive closure of $M$. If every linking edge passes the
matrix with $X = \emptyset$, and $(F \times G) \cap M^{+} = \emptyset$, then
the rule $(F,G)$ holds.
:::

::: proof
Take a path $a_0 \to a_1 \to \dots \to a_n$ in $L$ with $n \ge 1$. Each step
is a linking edge, so its edge kind is $\mathsf{normal}$ or $\mathsf{build}$,
and with $X = \emptyset$ it passes only if
$(\kappa a_{i-1}, \kappa a_i) \in M$. By induction on $n$,
$(\kappa a_0, \kappa a_n) \in M^{+}$: the case $n = 1$ is the step itself,
and a path of length $n+1$ adds one pair of $M$ to a pair of $M^{+}$. If
$\kappa a_0 \in F$ and $\kappa a_n \in G$, the pair would lie in
$(F \times G) \cap M^{+} = \emptyset$, a contradiction.
:::

For the rule of `Cargo.toml`, $F$ is
[contract, ports, store-adapter, inbound, client-library, client]{.value of="unreachable:from"} and
$G$ is [domain, mapping, worker]{.value of="unreachable:to"}. From $F$,
$M^{+}$ reaches only [client-library, contract, ports]{.value of="closure:from-F"}, so
$(F \times G) \cap M^{+}$ is [empty]{.value of="closure:overlap"}: the rule
holds for every graph the matrix admits, and M6 needs an exception to break
it.

::: {.proposition #prop:fixpoint title="The fixed point is reached in at most |C| steps"}
`grow` maps $S \mapsto S \cup \mathrm{succ}(S)$, which is monotone and
bounded by $C$; each step that does not stop adds at least one crate, so
`reachable` returns after at most $|C| =$ [14]{.value of="crates"} steps, and
its result is $\mathrm{reach}(a)$.
:::

#### Why `atLeastAsUnstable`{.role-instab} may cross-multiply {.unnumbered}

For a linking edge $(a,b)$, $C_e(a) \ge 1$ and $C_a(b) \ge 1$, so both
denominators of $I(a) \ge I(b)$ are positive, and the inequality is
equivalent to $C_e(a)\,(C_e(b)+C_a(b)) \ge C_e(b)\,(C_e(a)+C_a(a))$, which
`atLeastAsUnstable`{.role-instab} evaluates in integers.

#### The matrix already rejects every single edge that would break stability {.unnumbered}

The docs build adds each ordered pair of crates that is not yet an edge and
keeps the graph acyclic, one pair at a time, and recomputes $I$ with the
functions of `lib.nix`. @tbl:sdp lists the additions after which some edge
has $I(a) < I(b)$, and checks each against the matrix: none of the added
edges is in its source kind's `may-depend-on`{.role-allowed} row
([0]{.value of="sdp-additions:allowed"} are). The rule `stability` therefore
fires only after an exception, as in M6b.

::: {.generated of="sdp-additions" #tbl:sdp}
::: caption
The single-edge additions that break the stable-dependencies rule, crate
names without the `sismatic-` prefix. The last column names the edge that
then has $I(a) < I(b)$: the added edge itself, or an existing edge whose
target the addition makes less stable.
:::
:::

#### Ports as capability sets {.unnumbered}

Write $\mathrm{caps}(c)$ for the union of the methods of the ports crate $c$
may name, and $\mathrm{needs}(c)$ for the set of methods $c$ calls. Interface
segregation is the requirement $\mathrm{caps}(c) \subseteq \mathrm{needs}(c)$.
The split of @lst:reconcile meets it for `sismatic-sync`: its ports are
`WriteStore`{.role-port} and `Reconcile`{.role-port}, so `claim_next`,
`settle` and `in_flight` are outside $\mathrm{caps}(\texttt{sismatic-sync})$,
and clippy keeps them there (@lst:anatomy-clippy).
