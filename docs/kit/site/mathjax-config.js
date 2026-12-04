// MathJax for the pages that docs/kit/filters/site.lua writes, served from the
// site itself: MathJax (nixpkgs) and its font (@mathjax/mathjax-newcm-font,
// pinned in docs/nix/mk-docs.nix) sit next to this file, so no formula makes
// a request to a third party. pymdownx.arithmatex (generic) marks the math.
const base = new URL(".", document.currentScript.src).href;
window.MathJax = {
  loader: { paths: { fonts: base + "mathjax-fonts" } },
  tex: {
    inlineMath: [["\\(", "\\)"]],
    displayMath: [["\\[", "\\]"]],
    processEscapes: true,
    processEnvironments: true,
  },
  options: {
    ignoreHtmlClass: ".*|",
    processHtmlClass: "arithmatex",
  },
};
// Material's instant navigation swaps pages without a reload.
if (typeof document$ !== "undefined") {
  document$.subscribe(() => {
    if (window.MathJax && MathJax.typesetPromise) {
      MathJax.startup.output.clearCache();
      MathJax.typesetClear();
      MathJax.texReset();
      MathJax.typesetPromise();
    }
  });
}
