# The documentation build. Called by `lib.mkDocs` in docs/flake.nix.
{
  pkgs,
  src,
  workspace,
  rootValues,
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
      mkdir $out && cp ${job}.pdf ${job}.log $out/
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
      src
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

  # The kit's own test: a Markdown page through the template to a PDF.
  smoke = lualatex {
    name = "smoke";
    dir = toLatex {
      name = "smoke";
      markdown = "${kit}/test/smoke.md";
    };
  };
}
