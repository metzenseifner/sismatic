# The `dependency-graph` check: fails evaluation at the first rule of
# `lib.nix` that the workspace breaks, with that rule's message. A passing run
# builds a derivation that prints the instability table, so `nix log` shows
# the numbers it checked.
#
# Called from flake.nix as `import ./nix/dependency-graph { inherit lib pkgs; root = ./.; }`.
{
  lib,
  pkgs,
  root,
}:
let
  graph = import ./lib.nix { inherit lib root; };
in
assert lib.all (r: lib.assertMsg r.ok r.message) graph.rules;
pkgs.runCommand "dependency-graph-ok" { } ''
  cat <<'EOF'
  ${graph.messages.passed}EOF
  touch $out
''
