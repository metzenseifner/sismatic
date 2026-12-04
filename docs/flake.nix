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
      lib.mkDocs =
        { pkgs, src }:
        import ./nix/mk-docs.nix {
          inherit pkgs src;
          kit = ./kit;
        };
    };
}
