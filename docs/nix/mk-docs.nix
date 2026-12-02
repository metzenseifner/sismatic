# The documentation build. Called by `lib.mkDocs` in docs/flake.nix.
{
  pkgs,
  src,
  repo,
  workspace,
  rootValues,
  revision,
  kit,
}:
let
  # Think: a pinned TeX Live with only the packages the kit loads, so the
  # closure stays small (scheme-full is 6.3 GiB) and a package the kit starts
  # to need fails the build instead of resolving from a local installation.
  texlive = pkgs.texlive.combine {
    inherit (pkgs.texlive)
      scheme-basic
      koma-script
      fontspec
      unicode-math
      lm
      lm-math
      babel-english
      microtype
      booktabs
      multirow
      tools
      listings
      listingsutf8
      pgf
      tikzmark
      tikzfill
      pdflscape
      caption
      enumitem
      amscls
      tcolorbox
      environ
      trimspaces
      etoolbox
      hyperref
      placeins
      pdftexcmds
      pdfcol
      preview
      standalone
      luatex85
      pdfcrop
      varwidth
      xkeyval
      luaotfload
      lualatex-math
      iftex
      infwarerr
      kvoptions
      ;
  };

  # Markdown to LaTeX through the kit's template.
  toLatex =
    { name, markdown }:
    pkgs.runCommand "${name}-tex" { nativeBuildInputs = [ pkgs.pandoc ]; } ''
      mkdir $out
      pandoc --from=markdown --to=latex --standalone --no-highlight \
        --template=${kit}/studyunit.latex ${markdown} -o $out/${name}.tex
    '';

  # LaTeX to PDF. Three LuaLaTeX runs, because tikzmark positions and
  # cross-references are read from the previous run's .aux file. A TeX error
  # or a glyph missing from the fonts fails the build.
  lualatex =
    {
      name,
      dir,
      main ? "${name}.tex",
    }:
    let
      job = pkgs.lib.removeSuffix ".tex" main;
    in
    pkgs.runCommand "${name}-pdf" { nativeBuildInputs = [ texlive ]; } ''
      cp -r ${dir} unit && chmod -R u+w unit && cd unit
      export HOME=$TMPDIR TEXMFVAR=$TMPDIR/texmf-var TEXINPUTS=.:${kit}//:
      for _ in 1 2 3; do
        lualatex -interaction=nonstopmode -halt-on-error ${main} > run.log \
          || { grep -A8 '^!' ${job}.log; exit 1; }
      done
      if grep -n 'Missing character' ${job}.log; then
        echo "glyphs missing from the fonts (above)"; exit 1
      fi
      mkdir $out && cp ${job}.pdf ${job}.log ${job}.aux $out/
    '';
in
rec {
  inherit
    texlive
    toLatex
    lualatex
    src
    ;

  # The kit's tests, each a sample with its recorded result:
  # - the lint (filters/lint.lua): the complete dialect sample passes, and the
  #   sample with a violation per rule fails with the recorded findings;
  # - the anchors (filters/anchors.lua, filters/figures.lua) against the small
  #   repository in test/anchors/root: the passing sample resolves to the
  #   recorded text, and the failing samples fail with the recorded errors;
  # - the evidence filter (filters/evidence.lua) against test/evidence, and
  #   the numbering filter (filters/numbers.lua) against test/numbers, the
  #   same way.
  kit-tests = pkgs.runCommand "kit-tests" { nativeBuildInputs = [ pkgs.pandoc ]; } ''
    cd ${kit}/test
    # Fails unless "$@" fails, with stderr lines matching $pattern equal to $expected.
    fails() {
      local pattern=$1 expected=$2; shift 2
      if "$@" 2> $TMPDIR/err; then
        echo "expected a failure: $*"; exit 1
      fi
      grep -E "$pattern" $TMPDIR/err > $TMPDIR/found || true
      diff -u "$expected" $TMPDIR/found
    }
    lint() { pandoc --lua-filter=${kit}/filters/lint.lua -t native -o /dev/null "$1"; }
    lint dialect.md
    fails '^[DULRW] ' lint-fail.expected lint lint-fail.md

    root=${kit}/test/anchors/root
    anchors() { pandoc --lua-filter=${kit}/filters/anchors.lua -M source-root=$root -t plain "$1"; }
    anchors anchors/pass.md > $TMPDIR/pass
    diff -u anchors/pass.expected $TMPDIR/pass
    fails '^anchor:' anchors/fail.expected anchors anchors/fail.md
    figures() { pandoc lua ${kit}/filters/figures.lua $root anchors/figures $TMPDIR/fig $TMPDIR/used; }
    fails '^anchor:' anchors/figures-fail.expected figures
    diff -u anchors/figures.expected $TMPDIR/fig/fig.tex

    evidence() {
      pandoc --lua-filter=${kit}/filters/evidence.lua \
        -M evidence=${kit}/test/evidence/evidence.json -t plain "$1"
    }
    evidence evidence/pass.md > $TMPDIR/evidence-pass
    diff -u evidence/pass.expected $TMPDIR/evidence-pass
    fails '^evidence:' evidence/fail.expected evidence evidence/fail.md

    numbers() { pandoc --lua-filter=${kit}/filters/numbers.lua -t markdown --wrap=none "$1"; }
    numbers numbers/pass.md > $TMPDIR/numbers-pass
    diff -u numbers/pass.expected $TMPDIR/numbers-pass
    fails '^numbers:' numbers/fail.expected numbers numbers/fail.md
    touch $out
  '';

  # The lint on the architecture unit: dialect, tints, raw LaTeX, wording.
  lint-architecture = pkgs.runCommand "lint-architecture" { nativeBuildInputs = [ pkgs.pandoc ]; } ''
    pandoc --lua-filter=${kit}/filters/lint.lua -t native -o /dev/null \
      ${../units/architecture/sections}/*.md
    touch $out
  '';

  # Every tool output, number and computed table of the architecture guide
  # (units/architecture/evidence/default.nix).
  architecture-evidence = import ../units/architecture/evidence {
    inherit (pkgs) lib;
    inherit
      pkgs
      repo
      workspace
      rootValues
      ;
  };

  # Filter 1 on the architecture unit: every excerpt, line number and quoted
  # file resolved against `src`, the figures' references replaced. The output
  # is pandoc's JSON, the input of the next filter. The build also fails when
  # `src` holds a file that nothing quotes, so `src` stays the smallest set
  # whose edits change the guide.
  architecture-anchors =
    pkgs.runCommand "architecture-anchors" { nativeBuildInputs = [ pkgs.pandoc ]; }
      ''
        mkdir $out
        pandoc --lua-filter=${kit}/filters/anchors.lua \
          -M source-root=${src} -M used-files=$TMPDIR/used-sections \
          -t json -o $out/unit.json ${../units/architecture/sections}/*.md
        pandoc lua ${kit}/filters/figures.lua ${src} ${../units/architecture/figures} \
          $out/figures $TMPDIR/used-figures
        sort -u $TMPDIR/used-sections $TMPDIR/used-figures > $out/quoted-files
        (cd ${src} && find . -type f | sed 's|^\./||' | sort) > $TMPDIR/src-files
        unquoted=$(comm -23 $TMPDIR/src-files $out/quoted-files)
        if [ -n "$unquoted" ]; then
          echo "files in src that the unit does not quote (remove them from the fileset):"
          echo "$unquoted"
          exit 1
        fi
      '';

  # Filter 2 on the output of filter 1: evidence, values and generated tables
  # filled in, and the figures' values replaced; the generated figure of the
  # kinds joins the figures. Fails on an id the evidence lacks and on an id of
  # the evidence the guide never uses.
  architecture-evidenced =
    pkgs.runCommand "architecture-evidenced" { nativeBuildInputs = [ pkgs.pandoc ]; }
      ''
        mkdir $out
        pandoc lua ${kit}/filters/figvalues.lua ${architecture-evidence}/evidence.json \
          ${architecture-anchors}/figures $out/figures $TMPDIR/figure-ids
        cp ${architecture-evidence}/figures/kinds.tex $out/figures/
        pandoc -f json ${architecture-anchors}/unit.json \
          --lua-filter=${kit}/filters/evidence.lua \
          -M evidence=${architecture-evidence}/evidence.json -M figure-ids=$TMPDIR/figure-ids \
          -t json -o $out/unit.json
      '';

  # Filter 3 on the output of filter 2: sections, stanzas, tables, figures and
  # propositions numbered, every cross-reference a link with its label.
  # `numbers.json` (id -> label) is what both writers' outputs are checked
  # against.
  architecture-numbered =
    pkgs.runCommand "architecture-numbered" { nativeBuildInputs = [ pkgs.pandoc ]; }
      ''
        mkdir $out
        cp -r ${architecture-evidenced}/figures $out/figures
        pandoc -f json ${architecture-evidenced}/unit.json \
          --lua-filter=${kit}/filters/numbers.lua -M numbers=$out/numbers.json \
          -t json -o $out/unit.json
      '';

  # The stage both writers share: each drawn stanza becomes a TikZ file in
  # figures/, made once for the PDF and the site; figures/roles.tex is the
  # role registry of the front matter.
  architecture-drawn =
    pkgs.runCommand "architecture-drawn" { nativeBuildInputs = [ pkgs.pandoc ]; }
      ''
        mkdir $out
        cp -r ${architecture-numbered}/figures $out/figures
        chmod -R u+w $out/figures
        pandoc -f json ${architecture-numbered}/unit.json \
          --lua-filter=${kit}/filters/drawn.lua -M figures=$out/figures \
          -t json -o $out/unit.json
      '';

  provenance = "sismatic, revision ${revision}";

  # Writer 1: the LaTeX source of the PDF, with its figures, as a build
  # output of its own (`nix build .#…architecture-tex` to read it).
  architecture-tex = pkgs.runCommand "architecture-tex" { nativeBuildInputs = [ pkgs.pandoc ]; } ''
    mkdir $out
    cp -r ${architecture-drawn}/figures $out/figures
    pandoc -f json ${architecture-drawn}/unit.json \
      --lua-filter=${kit}/filters/latex.lua \
      --template=${kit}/studyunit.latex --standalone --no-highlight \
      -M provenance=${pkgs.lib.escapeShellArg provenance} \
      -t latex -o $out/architecture.tex
  '';

  # Every figure on its own, as an SVG for the site: the same TikZ files the
  # PDF inputs, compiled through kit/figwrap.tex.
  architecture-svg =
    pkgs.runCommand "architecture-svg"
      {
        nativeBuildInputs = [
          texlive
          pkgs.poppler-utils
          pkgs.ghostscript
        ];
      }
      ''
        mkdir -p $out work
        cp -r ${architecture-drawn}/figures work/figures
        chmod -R u+w work && cd work
        export HOME=$TMPDIR TEXMFVAR=$TMPDIR/texmf-var TEXINPUTS=.:${kit}//:
        for f in figures/*.tex; do
          name=$(basename $f .tex)
          [ $name = roles ] && continue
          for _ in 1 2; do
            lualatex -interaction=nonstopmode -halt-on-error -jobname=$name \
              "\def\FIGNAME{$name}\input{figwrap}" > $name.run \
              || { grep -A8 '^!' $name.log; exit 1; }
          done
          if grep -n 'Missing character' $name.log; then echo "$name: glyphs missing"; exit 1; fi
          pdfcrop --margins 4 $name.pdf $name-crop.pdf > /dev/null
          pdftocairo -svg $name-crop.pdf $out/$name.svg
        done
      '';

  # Writer 2: the page for the site, its SVGs and its stylesheet. The page
  # goes to docs/ through the docs app; nothing here is committed.
  architecture-site = pkgs.runCommand "architecture-site" { nativeBuildInputs = [ pkgs.pandoc ]; } ''
    mkdir -p $out/figures
    pandoc -f json ${architecture-drawn}/unit.json -t ${kit}/filters/site.lua \
      -M provenance=${pkgs.lib.escapeShellArg provenance} -M pdf=architecture.pdf \
      -o $out/architecture.md
    cp ${architecture-svg}/*.svg $out/figures/
    cp ${kit}/site/studyunit.css $out/
  '';

  # The PDF, with two checks: no line of prose more than 2 pt too wide (code
  # breaks its lines; a drawn stanza is a box of its own and is not prose),
  # and the same numbers in the PDF and on the site (kit/checknumbers.py).
  architecture-pdf =
    let
      pdf = lualatex {
        name = "architecture";
        dir = architecture-tex;
      };
    in
    pkgs.runCommand "architecture-pdf" { nativeBuildInputs = [ pkgs.python3 ]; } ''
      wide=$(grep -E '^Overfull \\hbox \(([0-9.]+)pt too wide\) in paragraph' ${pdf}/architecture.log \
        | awk -F'[(p]' '$2 > 2' || true)
      if [ -n "$wide" ]; then
        echo "prose more than 2pt too wide:"; echo "$wide"; exit 1
      fi
      python3 ${kit}/checknumbers.py ${architecture-numbered}/numbers.json \
        ${pdf}/architecture.aux ${architecture-site}/architecture.md
      mkdir $out
      cp ${pdf}/architecture.pdf $out/
    '';

  # MathJax for the site, served from it: the nixpkgs package and its font,
  # pinned here, so a formula makes no request to a third party.
  mathjaxFont = pkgs.fetchurl {
    url = "https://registry.npmjs.org/@mathjax/mathjax-newcm-font/-/mathjax-newcm-font-4.1.3.tgz";
    hash = "sha256-h9e4acaiphadmlOsxOq2yEapy+EXUnOCJkYbtQcMi4g=";
  };

  # ---------------------------------------------------------------- the surface
  # What the root flake uses: `site`, `pdf`, `tex` and `checks`.

  # Everything the docs app installs into docs/ before MkDocs runs, at the
  # paths the pages and mkdocs.yml name. Generated; nothing of it is committed.
  site = pkgs.runCommand "docs-site" { } ''
    mkdir -p $out/architecture/figures $out/stylesheets $out/javascripts/mathjax-fonts/mathjax-newcm-font
    cp ${architecture-site}/architecture.md $out/architecture.md
    cp ${architecture-pdf}/architecture.pdf $out/architecture.pdf
    cp ${architecture-site}/figures/*.svg $out/architecture/figures/
    cp ${kit}/site/studyunit.css $out/stylesheets/
    cp ${kit}/site/mathjax-config.js $out/javascripts/
    # Without the package's symlink es5 -> . (a loop for MkDocs' copy).
    mkdir $out/javascripts/mathjax
    for entry in ${pkgs.mathjax}/lib/node_modules/mathjax/*; do
      [ -L "$entry" ] || cp -r "$entry" $out/javascripts/mathjax/
    done
    # Its Markdown files would become pages of the site.
    find $out/javascripts -name '*.md' -delete
    tar xzf ${mathjaxFont} -C $TMPDIR
    cp -r $TMPDIR/package/svg $out/javascripts/mathjax-fonts/mathjax-newcm-font/svg
  '';

  pdf = architecture-pdf;
  tex = architecture-tex;

  # Every check of the documentation; the PDF build checks prose width and
  # that both outputs show the same numbers.
  checks = {
    docs-kit = kit-tests;
    docs-lint = lint-architecture;
    docs-smoke = smoke;
    docs-architecture = architecture-pdf;
  };

  # The kit's own test: a Markdown page through the template to a PDF.
  smoke = lualatex {
    name = "smoke";
    dir = toLatex {
      name = "smoke";
      markdown = "${kit}/test/smoke.md";
    };
  };
}
