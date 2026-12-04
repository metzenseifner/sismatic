# The documentation build. Called by `lib.mkDocs` in docs/flake.nix.
{
  pkgs,
  src,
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
{
  inherit
    texlive
    toLatex
    lualatex
    src
    ;

  # The lint (kit/filters/lint.lua) on the two dialect samples: the complete
  # one must pass, and the one with a violation per rule must fail with
  # exactly the findings recorded next to it.
  kit-tests = pkgs.runCommand "kit-tests" { nativeBuildInputs = [ pkgs.pandoc ]; } ''
    cd ${kit}/test
    lint() { pandoc --lua-filter=${kit}/filters/lint.lua -t native -o /dev/null "$1"; }
    lint dialect.md
    if lint lint-fail.md 2> $TMPDIR/err; then
      echo "lint-fail.md passed the lint"; exit 1
    fi
    grep -E '^[DULRW] ' $TMPDIR/err > $TMPDIR/found || true
    diff -u lint-fail.expected $TMPDIR/found
    touch $out
  '';

  # The lint on the architecture unit: dialect, tints, raw LaTeX, wording.
  lint-architecture = pkgs.runCommand "lint-architecture" { nativeBuildInputs = [ pkgs.pandoc ]; } ''
    pandoc --lua-filter=${kit}/filters/lint.lua -t native -o /dev/null \
      ${../units/architecture/sections}/*.md
    touch $out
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
