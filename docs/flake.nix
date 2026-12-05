{
  description = "sismatic documentation: study units written in Markdown, built into a PDF and MkDocs pages";

  # The root flake sets `docs.inputs.nixpkgs.follows = "nixpkgs"`, so the
  # documentation builds with the same package set as the code it quotes.
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs =
    { self, nixpkgs }:
    {
      # The one entry point the root flake calls. `src` is the part of the
      # repository the units may quote, as a `lib.fileset` source; a file
      # outside it is invisible to the build.
      # `workspace` is the root's crane setup ({ src, craneLib, commonArgs,
      # cargoArtifacts }), which the guides' clippy, cargo-deny and cargo runs
      # build on; `repo` is the repository as a path (the root's `./.`), from
      # which the evidence reads while evaluating, by path arithmetic only, so
      # nothing has to be realised first; `rootValues` are facts only the root knows, such as the
      # pinned crane revision.
      lib.mkDocs =
        {
          pkgs,
          src,
          repo,
          workspace,
          rootValues ? { },
          # The source revision, printed in the PDF's foot and on the page.
          revision ? "unknown",
        }:
        import ./nix/mk-docs.nix {
          inherit
            pkgs
            src
            repo
            workspace
            rootValues
            revision
            ;
          kit = ./kit;
        };
    };
}
