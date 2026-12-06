# Exercises {#sec:exercises}

1. `sismatic-store-memory` gains `sismatic-translate = { workspace = true }`.
   Which rule fails first, and what does the third line of the message say?
2. Add an exception for the edge of Exercise 1. Which rule fails now, and
   with how many paths?
3. In step W4 of @sec:worked, compute `I`{.role-instab} of `sismatic-ingest`
   by hand.
4. `linking` drops dev edges before instability is computed. If it kept them,
   what would `I`{.role-instab} of `sismatic-store-memory` be?
5. Use @prop:closure to decide whether adding `"mapping"` to the
   `may-depend-on`{.role-allowed} list of `inbound` can break the
   reachability rule without any exception.
6. @tbl:probe lists two call forms that `disallowed-types`{.role-port}
   misses. Explain why neither lets `sismatic-sync` call `claim_next` in
   production code.

::: answers
1. The rule `forbidden`; the third line is
   ``sismatic-store-memory is kind `store-adapter`, sismatic-translate is kind `mapping`; `store-adapter` may depend on: ports, contract``{.quote of="E1"}
   (run E1).
2. The rule `unreachable`, with [3]{.value of="E2:paths"} paths:
   `sismatic-store-memory` reaches `sismatic-translate`, `sismatic-core` and
   `sismatic-catalog-macros` (run E2). `sismatic-http-api` reaches
   `sismatic-store-memory` only through a dev edge, so it adds no path.
3. $C_e = 3$ (`sismatic-api-types`, `sismatic-core`, `sismatic-store`),
   $C_a = 0$, so $I = 3/3 = 1.00$, as the W4 table prints
   ([1.00]{.value of="W4:I:sismatic-ingest"}).
4. Its dependents would be `sismatic-server` (normal), `sismatic-http-api`
   (dev) and `sismatic-intent-relay` (dev), so $C_a = 3$, $C_e = 2$ and
   $I = 2/5 = 0.40$, instead of the
   [0.67]{.value of="I:sismatic-store-memory"} the check prints. A crate that
   only tests use would then look stable, and edges toward it would pass the
   stability rule for the wrong reason.
5. Yes. With $(\texttt{inbound}, \texttt{mapping}) \in M$, the pair lies in
   $(F \times G) \cap M^{+}$, so the premise of the proposition fails, and an
   edge `sismatic-http-api` → `sismatic-translate` would pass the matrix and
   fail the rule `unreachable`.
6. Both forms name the concrete adapter
   `MemoryOutbox`{.quote file="crates/sismatic-store-memory/src/outbox.rs"}, which lives in
   `sismatic-store-memory`; kind `worker` may depend on `store-adapter` only
   through `dev-may-depend-on`{.role-allowed}, so only tests of
   `sismatic-sync` can name it.
:::
