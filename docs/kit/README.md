# The study-unit kit

A study unit is one Markdown file under `docs/units/<unit>/`, with its TikZ
figures next to it. One pandoc pipeline reads it and writes two outputs: a PDF
(LaTeX through `studyunit.latex` and `studyunit.sty`, then LuaLaTeX) and a page
for the MkDocs Material site. Nothing generated is committed.

| File | Role |
|---|---|
| `studyunit.latex` | pandoc LaTeX template: document class, style file, writer shims, running head |
| `studyunit.sty` | the LaTeX style: fonts, palette, boxes, role registry, drawing helpers |
| `filters/lint.lua` | the dialect lint and tintlint (below); fails the build on any finding |
| `test/smoke.md` | one page through the template, built as `smoke` |
| `test/dialect.md` | every construct of the dialect; must lint clean |
| `test/lint-fail.md` | one violation per lint rule; its findings must equal `test/lint-fail.expected` |

The build is `docs/nix/mk-docs.nix`, called by the root flake through
`docs/flake.nix`.

## The dialect

The source is pandoc Markdown. The constructs below are the only ones the
filters give a meaning to; the lint rejects a div, span or code attribute that
is not in this list, so a typo fails the build instead of rendering as plain
text.

### Front matter

```yaml
---
title: The dependency-graph check      # head of every page: "Study unit · <title>"
tag: nix/dependency-graph              # monospace tag at the right of the head
roles:                                 # the correspondence colors, in legend order
  - key: allowed                       # used as .role-allowed
    tint: tGreen                       # a palette color of studyunit.sty
    token: may-depend-on               # what the legend and an empty role span show
    meaning: the kinds a kind may depend on, one row of $M$
    words: [may-depend-on, dev-may-depend-on, allowedKinds]
raw-latex: []                          # one reason per raw LaTeX use (see below)
---
```

`words` are the tokens that carry the role wherever they appear in code: a
code block with the `.roles` class tints them, and tintlint reports them where
they appear untinted. A word that is also common English (`to`, `from`) must
not be a role word; tint it by hand.

The palette colors are `tBlue`, `tOrange`, `tPurple`, `tGreen`, `tYellow`,
`tPink` and `tOpt` (gray). `tOlive` is the hue of the *How to think* box and
carries no role.

### Boxes (fenced divs)

| Markdown | PDF | Site |
|---|---|---|
| `::: tldr` | the summary box under a heading | `!!! abstract "In short"` |
| `::: keyidea` | key-idea box | `!!! tip "Key idea"` |
| `::: think` | *How to think* box, olive | `!!! info "How to think"` |
| `::: {.pitfall title="Pitfall: …"}` | pitfall box | `!!! warning "Pitfall: …"` |
| `::: answers` | answers box | `??? success "Answers"` (collapsed) |
| `::: {.proposition #prop:x title="…"}` | numbered proposition | `!!! note "Proposition N: …"` |
| `::: proof` | proof | `!!! quote "Proof"` |

A box may contain any blocks, including code blocks and lists.

### Stanzas

A stanza is a numbered, captioned code excerpt.

````markdown
::: {.stanza #lst:inbound}
```{.toml .roles file="Cargo.toml" start="[workspace.metadata.architecture.kinds.inbound]" end="dev-may-depend-on"}
```

::: caption
The inbound kind in `Cargo.toml`.
:::
:::
````

- **Source anchors.** A code block with `file`, `start` and `end` is filled
  from the repository: the excerpt runs from the one line that contains
  `start` to the first line after it that contains `end`. Zero or several
  lines containing `start`, or no line after it containing `end`, fail the
  build. `file` is relative to the repository root and must be in the docs
  build's `src` fileset. The block's body must be empty.
- **Gaps.** Several anchored blocks in one stanza are one excerpt with folds.
  `gap="…"` on a later block is the text of the fold line before it.
- **Tints.** `.roles` tints every role word. `tint-<role>="…"` tints one more
  token: the text must occur once in the excerpt, and `[…]` inside it marks
  the tinted part when the token needs context to be unique, as in
  `tint-crate='[from] = "sismatic-cli"'`. Several tokens for one role are
  separated by `|`.
- **Evidence.** `` ```{.out evidence="F1"}`` is filled with the message the
  check prints for mutation `F1`; the message comes from
  `nix/dependency-graph/lib.nix`.
- **Language classes:** `toml`, `nix`, `rust`, `console`, `out` (tool output),
  `text`.

### Inline

| Markdown | Meaning |
|---|---|
| `[may-depend-on]{.role-allowed}` | a tinted term in prose |
| `[]{.role-allowed}` | the role's token, tinted |
| `` `may-depend-on`{.role-allowed} `` | tinted inline code |
| `[]{.src-line file="Cargo.toml" start="…"}` | the line number of an anchor; with `end`, the range `a–b` |
| `[]{.value of="internal-edges"}` | a number computed from the repository |
| `[N]{.badge}` | a badge (`N`, `F`, `A`) |
| `[282–283]{.cite}` | a gray superscript reference |
| `@lst:x`, `@tbl:x`, `@fig:x`, `@sec:x`, `@prop:x` | a cross-reference: "Stanza 3", "Table 2", … |

A tinted code span holds one role. To tint part of a code fragment such as
`{ from, to, kind }`, write it as adjacent code spans, one per tinted part.

### Headings, tables, figures

- Headings carry ids for cross-references: `## The check {#sec:check}`. The
  heading `# Appendix {.appendix}` starts the appendix.
- A table's caption follows it as `: The caption. {#tbl:x}`.
- A figure is a TikZ file: `![The caption.](figures/tree.tex){#fig:tree}`.
  The PDF inputs it; the site shows the SVG compiled from the same file.

### Raw LaTeX

Raw LaTeX (`` `…`{=latex} `` or a `{=latex}` block) is a last resort. Every
use needs one entry in the front matter's `raw-latex` list, giving the reason;
the lint fails when the count of uses and the count of entries differ, and
prints each use.

## The lint

`filters/lint.lua` runs on the parsed Markdown (pandoc's AST), so it sees the
same structure the writers see. Each finding is one line:

| Code | Finding |
|---|---|
| `D` | a div, span or code class or attribute outside the dialect, or a role that the front matter does not declare |
| `U` | untinted inline code containing a role word (not checked after the appendix heading) |
| `L` | a code block containing a role word, with neither `.roles` nor a `tint-*` attribute |
| `R` | a raw LaTeX use, when the uses and the `raw-latex` entries differ in number |

Run it on a unit with
`pandoc --lua-filter=docs/kit/filters/lint.lua -t native -o /dev/null <unit>.md`.
