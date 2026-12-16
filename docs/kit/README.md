# The study-unit kit

A study unit is a directory `docs/units/<unit>/`: Markdown files under
`sections/`, read in name order as one document (the front matter is in the
first), and TikZ figures under `figures/`. One pandoc pipeline reads it and writes two outputs: a PDF
(LaTeX through `studyunit.latex` and `studyunit.sty`, then LuaLaTeX) and a page
for the MkDocs Material site. Nothing generated is committed.

| File | Role |
|---|---|
| `studyunit.latex` | pandoc LaTeX template: document class, style file, writer shims, running head |
| `studyunit.sty` | the LaTeX style: fonts, palette, boxes, role registry, drawing helpers |
| `filters/lint.lua` | the dialect lint and tintlint (below); fails the build on any finding |
| `filters/anchor.lua` | the anchor rule, shared by the next two |
| `filters/anchors.lua` | filter 1: fills excerpts, writes line numbers, checks file quotes and mark tokens |
| `filters/figures.lua` | the same for a figure's `\srcline`, `\srclines` and `\srcname`, run as `pandoc lua` |
| `filters/evidence.lua` | filter 2: fills evidence, values, quotes and generated tables from a unit's evidence JSON |
| `filters/figvalues.lua` | the same for a figure's `\srcvalue`, run as `pandoc lua` |
| `filters/numbers.lua` | filter 3: numbers sections, stanzas, tables, figures and propositions, and turns `@id` into labeled links |
| `filters/drawn.lua` | the stage both writers share: each drawn stanza becomes a TikZ file, and the front matter's roles `figures/roles.tex` |
| `filters/texinline.lua` | the dialect's inlines in LaTeX, shared by the drawn stage and the LaTeX writer |
| `filters/latex.lua` | writer 1: the dialect onto `studyunit.sty`, every counter set from the numbering |
| `filters/site.lua` | writer 2, a pandoc custom writer: Markdown for MkDocs Material, raw HTML where it has no form |
| `figwrap.tex` | one figure compiled on its own, for its SVG |
| `checknumbers.py` | the check that the PDF and the site show the same numbers |
| `site/studyunit.css` | the site's form of the sty: palette, stanzas, badges |
| `test/numbers/` | a sample that must number to `pass.expected`, and one that must fail with `fail.expected` |
| `test/evidence/` | an evidence JSON, a sample that must fill to `pass.expected`, and one that must fail with `fail.expected` |
| `test/anchors/` | a small repository (`root/`), a sample that must resolve to `pass.expected`, and samples that must fail with `fail.expected` and `figures-fail.expected` |
| `test/smoke.md` | one page through the template, built as `smoke` |
| `test/dialect.md` | every construct of the dialect; must lint clean |
| `test/lint-fail.md` | violations of every lint rule; its findings must equal `test/lint-fail.expected` |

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
```{.toml .roles file="Cargo.toml" start="[workspace.metadata.architecture.kinds.inbound]" before="# The device side"}
```

::: caption
The inbound kind in `Cargo.toml`.
:::
:::
````

- **Source anchors.** A code block with `file`, `start` and `end` is filled
  from the repository: the excerpt runs from the one line that contains
  `start` to the one line after it that contains `end`. Zero or several
  lines containing `start`, or zero or several lines after it containing
  `end`, fail the build, so an edit that adds a second match cannot move an
  excerpt silently. `before="…"` in place of `end` ends the excerpt before
  the one line after `start` that contains the text, without the blank lines
  in front of it; it suits an excerpt whose last line repeats later in the
  file and is followed by a unique comment or header. `file` alone is the
  whole file, and `start` alone is one line. `file` is relative to the
  repository root and must be in the docs build's `src` fileset. The block's body must be empty. An attribute value cannot start
  with a space (pandoc then reads the whole construct as text, which the lint
  reports); anchors are substrings, so leading indentation is never needed.
- **Gaps.** Several anchored blocks in one stanza are one excerpt with folds.
  `gap="…"` on a later block is the text of the fold line before it. Two
  blocks separated only by blank lines join without a fold line.
- **Tints.** `.roles` tints every role word. `tint-<role>="…"` tints one more
  token: the text must occur once in its block, and `«…»` inside it marks
  the tinted part when the token needs context to be unique, as in
  `tint-crate='«crates» = ["sismatic-client"]'` (guillemets, because brackets and
  braces occur in TOML, Nix and Rust). Several tokens for one role are
  separated by `|`.
- **Evidence.** `` ```{.out evidence="M1"}`` is filled with what a tool
  printed for the run `M1`: the dependency-graph check (its message comes
  from `nix/dependency-graph/lib.nix`), clippy or cargo-deny, run by the docs
  build on a changed copy of the repository. Evidence takes `tint-*` and
  `frame` like an excerpt.
- **Language classes:** `toml`, `nix`, `rust`, `console`, `out` (tool output),
  `text`.

### Drawn stanzas

A stanza with the class `.drawn` is typeset as a TikZ drawing, in the PDF and,
through the same TikZ, as an SVG on the site. Its one code block (an excerpt
or evidence) carries the marks; each mark finds its token by text, with the
rule of `tint-*`: zero or several matches fail the build.

````markdown
::: {.stanza .drawn #lst:anatomy}
```{.out evidence="M1" tint-crate="«sismatic-http-api» ->" frame="Either remove|kind, or, when"}
```

::: leaders
- `-> «sismatic-core»` is `showEdge e`, line []{.src-line file="nix/dependency-graph/lib.nix" start="showEdge = e:"}
:::

::: braces
- `allowedKinds e` is `[ "ports" "contract" ]`
:::

::: caption
The message of M1, segment by segment.
:::
:::
````

- `tint-<role>` tints the token and draws a brace labeled with the role's
  token over its first occurrence.
- `frame="…"` draws a gray frame around fixed text, `|`-separated.
- `::: leaders` is a list; each item starts with the token as inline code
  (found like a `tint-*` token, `«…»` included), and the rest of the item is
  the label at the end of the leader line.
- `::: braces` is a list of value braces: a token, then the value it holds
  in the example.

### Inline

| Markdown | Meaning |
|---|---|
| `[may-depend-on]{.role-allowed}` | a tinted term in prose |
| `[]{.role-allowed}` | the role's token, tinted |
| `` `may-depend-on`{.role-allowed} `` | tinted inline code |
| `[]{.src-line file="Cargo.toml" start="…"}` | the line number of an anchor; with `end`, the range `a–b` |
| `[]{.value of="internal-edges"}` | a value computed from the repository |
| `[31]{.value of="internal-edges"}` | the same, and the build fails unless the value is `31` |
| `[]{.value .code of="M1:allowedKinds"}` | a value that is code, typeset as code |
| `[no manifest uses]{.quote of="M4"}` | text quoted from evidence `M4`; the build fails unless the evidence contains it |
| `[Arc<dyn Trait>]{.quote file="crates/sismatic-store/src/lib.rs"}` | the same for a file |
| ``` ``kind `inbound`,``{.quote of="M1"} ``` | a quote as inline code, for quoted text that is code or output |
| `[N]{.badge}` | a badge (`N`, `F`, `A`) |
| `[282–283]{.cite}` | a gray superscript reference |
| `@lst:x`, `@tbl:x`, `@fig:x`, `@sec:x`, `@prop:x` | a cross-reference: "Stanza 3", "Table 2", … |

A tinted code span holds one role. To tint part of a code fragment such as
`{ from, to, kind }`, write it as adjacent code spans, one per tinted part.

### Generated tables and figures

`::: {.generated of="instability" #tbl:instab}` holds only a `::: caption`;
the build puts the table or figure named by `of` in its place, computed from
the repository.

### Headings, tables, figures

- Headings carry ids for cross-references: `## The check {#sec:check}`. The
  heading `# Appendix {.appendix}` starts the appendix.
- A table's caption follows it as `: The caption. {#tbl:x}`.
- A figure is a TikZ file: `![The caption.](figures/tree.tex){#fig:tree}`.
  The PDF inputs it; the site shows the SVG compiled from the same file.
- A figure file names repository facts with four macros, which the build
  replaces before compiling: `\srcline{file}{start}`, `\srclines{file}{start}{end}`
  (line numbers, found like an excerpt), `\srcvalue{id}` (a computed value)
  and `\srcname{file}{name}` (prints `name`, and fails the build unless the
  file contains it as a whole identifier). A macro left unreplaced is an undefined control
  sequence, so LaTeX fails too.

### Raw LaTeX

Raw LaTeX (`` `…`{=latex} `` or a `{=latex}` block) is a last resort. Every
use needs one entry in the front matter's `raw-latex` list, giving the reason;
the lint fails when the count of uses and the count of entries differ, and
prints each use.

## The anchor filter

`filters/anchors.lua` runs first on a unit, with `-M source-root=<src>`; `src`
is the part of the repository the root flake passes to `lib.mkDocs`, built
with `lib.fileset` from the files the guides quote and nothing else. The
filter fills each anchored block and records its `first-line` and
`last-line`, replaces each `.src-line` span with its numbers, and checks each
`.quote` that names a `file` (smart punctuation undone first, so `"x"` in the
source matches `"x"` in the file). Every broken anchor is reported, then the
build fails. The build also fails when `src` holds a file that no anchor
quotes, so an edit to any other file never rebuilds the documentation.

## The evidence filter

`filters/evidence.lua` runs second, on the output of the anchor filter, with
`-M evidence=<evidence.json>`. A unit's `evidence/default.nix` builds that
file: the check's messages for each run, evaluated from
`nix/dependency-graph/lib.nix` on changed copies of the manifests; the output
of clippy, cargo-deny and cargo on changed copies of the workspace, built
through the root's crane setup; and every computed number and table. The
filter fails on an id the evidence lacks, on a value whose written text
differs from the computed one, on a quote the evidence does not contain, and
on an id of the evidence the guide never uses, so the evidence holds what the
guide shows and nothing else.

## Numbering and cross-references

`filters/numbers.lua` runs third. It walks the unit once in document order and
gives each section, stanza (drawn ones included), captioned table, figure and
proposition its number, stored on the element as the attributes `number`
("3", "A.1") and `label` ("Stanza 3"). Both writers print those attributes,
and neither lets LaTeX or MkDocs count on its own, so a stanza has the same
number in the PDF and on the site. A heading with the class `appendix` starts
lettered numbering (Appendix A, A.1). Every `@id` becomes a link to the
element, labeled with its label; a reference to nothing, an id given twice,
and a reference to an unnumbered heading fail the build. The build writes the
labels to `numbers.json`, which the outputs are checked against.

## The writers

After numbering, `filters/drawn.lua` writes each drawn stanza as a TikZ file
in `figures/`, so the drawing exists once: the PDF inputs it, and the site
shows the SVG that `figwrap.tex`, `pdfcrop` and `pdftocairo` make of it, as of
every other figure. Then two writers run on the same document.

- **LaTeX** (`filters/latex.lua` with `studyunit.latex`): boxes become the
  sty's tcolorboxes, a stanza becomes `srcstanza` with one `lstlisting` per
  block (its own line numbers, `\srcfold` between blocks, tints through
  `escapechar`), and LaTeX's section, stanza, table, figure and proposition
  counters are set from `numbers.lua` before each element. The generated
  `.tex` is a build output of its own. The PDF build fails on a line of prose
  more than 2pt too wide; code breaks its long lines, and inline code may
  break after `/ . _ : - [ ( =`.
- **Site** (`filters/site.lua`, a custom writer): boxes become admonitions
  (answers collapsed), headings carry their numbers one level down from the
  page title, and a stanza becomes a `<figure>` whose code is HTML-escaped
  `<pre><code>` with line numbers and tints as `<span>`s, without syntax
  colors. Material's copy button applies to that code; the line numbers are
  hidden while it copies (`site/studyunit.css`).

`checknumbers.py` compares LaTeX's `.aux` and the site page with
`numbers.json`; the PDF build fails on any difference.

## The lint

`filters/lint.lua` runs on the parsed Markdown (pandoc's AST), so it sees the
same structure the writers see. Each finding is one line:

| Code | Finding |
|---|---|
| `D` | a div, span or code class or attribute outside the dialect, or a role that the front matter does not declare |
| `U` | untinted inline code containing a role word (not checked after the appendix heading) |
| `L` | a code block containing a role word, with neither `.roles` nor a `tint-*` attribute |
| `R` | a raw LaTeX use, when the uses and the `raw-latex` entries differ in number |
| `W` | a word or phrase the house style bans, in prose (code is not checked): any form of "invocation"; British spellings ("colour", "grey", "misspelt"); the intensifiers "actually", "exactly", "precisely", "genuinely", "simply", "critically", "of course", "the whole point", "the real reason", "honest answer" |

Run it on a unit with
`pandoc --lua-filter=docs/kit/filters/lint.lua -t native -o /dev/null <unit>.md`.
