# The evidence of the architecture guide: every tool output, number and
# computed table the guide shows, produced from the repository by the docs
# build. Nothing here is typed in by hand except the changes the runs make.
#
# A run is a list of edits to a copy of the repository:
#   { file; old; new; }   replace the one occurrence of `old` (any other count fails)
#   { file; append; }     add text at the end
#   { file; text; }       the file's whole text (a new file, or a replacement)
#   { file; delete = true; }
# Runs of the dependency-graph check are evaluated: `lib.nix` reads the edited
# files through its `readFile` and `pathExists` arguments, so its rules and
# messages are the check's own. Runs of clippy, cargo-deny and cargo build a
# copy of the workspace with the edits applied, through the root's crane setup.
#
# The result, `$out/evidence.json`, maps ids to texts:
#   evidence.<id>   what a tool printed, cut to the part the guide shows
#   values.<id>     a number or a short list
#   tables.<id>     { header = [ ... ]; rows = [ [ ... ] ]; } with Markdown cells
# and `$out/figures/kinds.tex` is the generated figure of the kinds.
{
  lib,
  pkgs,
  # The root's crane setup: { src, craneLib, commonArgs, cargoArtifacts }.
  workspace,
  # The repository as a path (the root flake's `./.`). Files read while
  # evaluating are read from it with path arithmetic, as the root's own
  # dependency-graph check reads them: a string with store context, such as
  # `"${src}/..."`, would have to be realised first, which `nix flake check
  # --no-build` refuses for a filtered source.
  repo,
  # Facts only the root flake knows, such as the pinned crane revision.
  rootValues ? { },
}:
let
  # The workspace as a store path, for derivations only.
  root = workspace.src.outPath or workspace.src;
  graphLib = repo + "/nix/dependency-graph/lib.nix";

  # ---------------------------------------------------------------- edits

  original = file: if builtins.pathExists (repo + "/${file}") then builtins.readFile (repo + "/${file}") else null;
  occurrences = needle: hay: builtins.length (lib.splitString needle hay) - 1;

  applyEdit =
    files: e:
    let
      current = if files ? ${e.file} then files.${e.file} else original e.file;
      n = if current == null then 0 else occurrences e.old current;
    in
    files
    // {
      ${e.file} =
        if e ? text then
          e.text
        else if e ? delete then
          null
        else if e ? append then
          current + e.append
        else
          assert lib.assertMsg (n == 1)
            "evidence: `${e.old}` occurs ${toString n} times in ${e.file}, not once; the run no longer applies";
          builtins.replaceStrings [ e.old ] [ e.new ] current;
    };
  filesOf = edits: lib.foldl' applyEdit { } edits;

  # The rules of lib.nix over the repository with `edits` applied.
  graphOf =
    edits:
    let
      files = filesOf edits;
      # An attribute name cannot carry the store path's string context.
      relOf = p: lib.removePrefix "${toString repo}/" (toString p);
    in
    import graphLib {
      inherit lib;
      root = repo;
      readFile =
        p:
        let
          r = relOf p;
        in
        if files ? ${r} then
          (if files.${r} == null then throw "evidence: ${r} is deleted in this run" else files.${r})
        else
          builtins.readFile p;
      pathExists =
        p:
        let
          r = relOf p;
        in
        if files ? ${r} then files.${r} != null else builtins.pathExists p;
    };

  # Think: stop at the first failed rule, as default.nix does: a later rule may
  # not evaluate at all when an earlier one fails (a crate with no kind has no
  # `kindOf`), so `failures`, which judges every rule, is not usable here.
  firstFailed =
    rs:
    if rs == [ ] then
      null
    else if !(builtins.head rs).ok then
      builtins.head rs
    else
      firstFailed (builtins.tail rs);

  # What the check reports: the first failed rule, as the evaluator prints it
  # without its indentation, or the passing summary.
  verdictOf =
    edits:
    let
      g = graphOf edits;
      first = firstFailed g.rules;
    in
    if first == null then
      {
        ok = true;
        rule = null;
        text = lib.removeSuffix "\n" g.messages.passed;
        graph = g;
      }
    else
      {
        ok = false;
        rule = first.name;
        text = "error: " + lib.removeSuffix "\n" first.message;
        graph = g;
      };

  # ---------------------------------------------------------------- the runs

  dep = crate: table: line: {
    file = "crates/${crate}/Cargo.toml";
    old = "[${table}]\n";
    new = "[${table}]\n${line}\n";
  };
  exception = from: to: run: {
    file = "Cargo.toml";
    append = ''

      [[workspace.metadata.architecture.exceptions]]
      from = "${from}"
      to = "${to}"
      kind = "normal"
      reason = "run ${run} of the architecture guide"
    '';
  };

  # The dependency-graph runs, each with the change the guide's tables show.
  checkRuns = rec {
    M0 = {
      change = "none (control arm)";
      edits = [ ];
    };
    M1 = {
      change = "`sismatic-http-api` gains `sismatic-core`";
      edits = [ (dep "sismatic-http-api" "dependencies" "sismatic-core = { workspace = true }") ];
    };
    M2 = {
      change = "`sismatic-api-types` gains `sismatic-core`";
      edits = [ (dep "sismatic-api-types" "dependencies" "sismatic-core = { workspace = true }") ];
    };
    M3 = {
      change = "`sismatic-intent-relay` gains `sismatic-sync`";
      edits = [ (dep "sismatic-intent-relay" "dependencies" "sismatic-sync = { workspace = true }") ];
    };
    M4 = {
      change = "`sismatic-cli` drops `sismatic-core`; the exception stays";
      edits = [
        {
          file = "crates/sismatic-cli/Cargo.toml";
          old = ''sismatic-core = { workspace = true, features = ["ssh", "toml", "json", "yaml"] }'' + "\n";
          new = "";
        }
      ];
    };
    M5 = {
      change = "`sismatic-translate` removed from its kind";
      edits = [
        {
          file = "Cargo.toml";
          old = ''crates = ["sismatic-translate"]'';
          new = "crates = []";
        }
      ];
    };
    M6 = {
      change = "`sismatic-store` gains `sismatic-translate`, with an exception";
      edits = [
        (dep "sismatic-store" "dependencies" "sismatic-translate = { workspace = true }")
        (exception "sismatic-store" "sismatic-translate" "M6")
      ];
    };
    M6b = {
      change = "`sismatic-core` gains `sismatic-store-memory`, with an exception";
      edits = [
        (dep "sismatic-core" "dependencies" "sismatic-store-memory = { workspace = true }")
        (exception "sismatic-core" "sismatic-store-memory" "M6b")
      ];
    };
    M7 = {
      change = "`port-users.sismatic-sync`{.role-port} gains `WriteDrain`{.role-port}; `clippy.toml` unchanged";
      edits = [
        {
          file = "Cargo.toml";
          old = ''sismatic-sync = ["WriteStore", "Reconcile"]'';
          new = ''sismatic-sync = ["WriteStore", "Reconcile", "WriteDrain"]'';
        }
      ];
    };
    M8 = {
      change = "`sismatic-http-api` gains `sismatic-intent-relay` with `optional = true`";
      edits = [
        (dep "sismatic-http-api" "dependencies" "sismatic-intent-relay = { workspace = true, optional = true }")
      ];
    };
    B1 = {
      change = "`sismatic-http-api` gains `sismatic-core` as a build-dependency";
      edits = [ (dep "sismatic-http-api" "build-dependencies" "sismatic-core = { workspace = true }") ];
    };
    B2 = {
      change = "`sismatic-http-api` gains `sismatic-core` as a dev-dependency";
      edits = [ (dep "sismatic-http-api" "dev-dependencies" "sismatic-core = { workspace = true }") ];
    };
    E1 = {
      change = "`sismatic-store-memory` gains `sismatic-translate`";
      edits = [ (dep "sismatic-store-memory" "dependencies" "sismatic-translate = { workspace = true }") ];
    };
    E2 = {
      change = "E1, with an exception";
      edits = E1.edits ++ [ (exception "sismatic-store-memory" "sismatic-translate" "E2") ];
    };
    W1 = {
      change = "add `crates/sismatic-ingest` to `members` and `[workspace.dependencies]`";
      edits = [
        {
          file = "Cargo.toml";
          old = "members = [\n";
          new = "members = [\n  \"crates/sismatic-ingest\",\n";
        }
        {
          file = "Cargo.toml";
          old = "sismatic-translate = { path";
          new = "sismatic-ingest = { path = \"crates/sismatic-ingest\", version = \"0\" }\nsismatic-translate = { path";
        }
        {
          file = "crates/sismatic-ingest/Cargo.toml";
          text = builtins.readFile ./sismatic-ingest/Cargo.toml;
        }
        {
          file = "crates/sismatic-ingest/src/lib.rs";
          text = builtins.readFile ./sismatic-ingest/src/lib.rs;
        }
      ];
    };
    W2 = {
      change = "append `\"sismatic-ingest\"` to `kinds.worker.crates`";
      edits = W1.edits ++ [
        {
          file = "Cargo.toml";
          old = ''crates = ["sismatic-sync", "sismatic-intent-relay"]'';
          new = ''crates = ["sismatic-sync", "sismatic-intent-relay", "sismatic-ingest"]'';
        }
      ];
    };
    W3 = {
      change = "add `sismatic-ingest = [\"ReadStore\"]` under `port-users`{.role-port}";
      edits = W2.edits ++ [
        {
          file = "Cargo.toml";
          old = ''sismatic-intent-relay = ["WriteDrain", "Reconcile"]'' + "\n";
          new = ''sismatic-intent-relay = ["WriteDrain", "Reconcile"]'' + "\nsismatic-ingest = [\"ReadStore\"]\n";
        }
      ];
    };
    W4 = {
      change = "save the block W3 prints as `crates/sismatic-ingest/clippy.toml`";
      edits = W3.edits ++ [
        {
          file = "crates/sismatic-ingest/clippy.toml";
          text = (graphOf W3.edits).clippyBlock "sismatic-ingest" + "\n";
        }
      ];
    };
    W5 = {
      change = "in W4, add `sismatic-http-api` to the `[dependencies]` of `sismatic-ingest`";
      edits = W4.edits ++ [
        {
          file = "crates/sismatic-ingest/Cargo.toml";
          old = "sismatic-store = { workspace = true }\n";
          new = "sismatic-store = { workspace = true }\nsismatic-http-api = { workspace = true }\n";
        }
      ];
    };
    D4g = {
      change = "`sismatic-http-api` takes `sismatic-store-memory` as a normal dependency";
      edits = [ (dep "sismatic-http-api" "dependencies" "sismatic-store-memory = { workspace = true }") ];
    };
  };

  verdicts = builtins.mapAttrs (_: run: verdictOf run.edits) checkRuns;
  base = verdicts.M0.graph;

  # ---------------------------------------------------------------- built runs

  # The workspace with `edits` applied, as a source tree.
  treeOf =
    name: edits:
    pkgs.runCommand "evidence-tree-${name}" { } (
      ''
        cp -r ${root} $out
        chmod -R u+w $out
      ''
      + lib.concatStrings (
        lib.mapAttrsToList (
          file: text:
          if text == null then
            "rm $out/${file}\n"
          else
            "mkdir -p $(dirname $out/${file})\ncp ${pkgs.writeText "evidence-file" text} $out/${file}\n"
        ) (filesOf edits)
      )
    );

  inherit (workspace) craneLib;
  vendorDir = craneLib.vendorCargoDeps { inherit (workspace) src; };

  # One cargo command on a tree; its output and exit status, never a failed build.
  cargoRun =
    {
      name,
      tree,
      command,
      artifacts ? null,
      vendor ? vendorDir,
      extraInputs ? [ ],
    }:
    craneLib.mkCargoDerivation (
      workspace.commonArgs
      // {
        pname = "evidence-${name}";
        src = tree;
        cargoArtifacts = artifacts;
        cargoVendorDir = vendor;
        nativeBuildInputs = (workspace.commonArgs.nativeBuildInputs or [ ]) ++ extraInputs;
        doCheck = false;
        doInstallCargoArtifacts = false;
        buildPhaseCargoCommand = ''
          status=0
          { ${command}; } > $TMPDIR/output 2>&1 || status=$?
          echo $status > $TMPDIR/status
        '';
        installPhaseCommand = ''
          mkdir -p $out
          sed "s|$PWD/||g" $TMPDIR/output > $out/output
          cp $TMPDIR/status $out/status
        '';
      }
    );

  m9probe = ''

    /// The probe of run M9 of the architecture guide: names a port this crate
    /// may not hold.
    pub async fn drain_from_a_poll_loop(drain: &dyn sismatic_store::outbox::WriteDrain) {
        let _ = drain;
    }
  '';

  dBans = (builtins.fromTOML (builtins.readFile ./deny-only.toml)).deny;
  showBan =
    b:
    "  { crate = ${builtins.toJSON b.crate}, wrappers = ${builtins.toJSON b.wrappers}, reason = ${builtins.toJSON b.reason} },\n";
  withBans = bans: {
    file = "deny.toml";
    old = "\ndeny = [\n";
    new = "\ndeny = [\n" + lib.concatMapStrings showBan bans;
  };
  withoutSelf = map (
    b: if b.crate == "sismatic-core" then b // { wrappers = lib.remove "sismatic-core" b.wrappers; } else b
  ) dBans;

  clippyAll = "cargo clippy --workspace --all-targets --color never -- --deny warnings";
  denyBans = "cargo deny --color never --offline check bans";
  denyInputs = [ pkgs.cargo-deny ];

  builtRuns = {
    M9 = {
      change = "`sismatic-sync` names `&dyn sismatic_store::outbox::WriteDrain`{.role-port}";
      edits = [
        {
          file = "crates/sismatic-sync/src/lib.rs";
          append = m9probe;
        }
      ];
      command = clippyAll;
      artifacts = workspace.cargoArtifacts;
    };
    P1 = {
      edits = [ ];
      command = "cargo clippy -p sismatic-sync --color never -- --deny warnings";
      artifacts = workspace.cargoArtifacts;
    };
    C1 = {
      change = "`sismatic-core` gains `sismatic-sync`";
      edits = [ (dep "sismatic-core" "dependencies" "sismatic-sync = { workspace = true }") ];
      command = "cargo metadata --format-version 1 --offline";
    };
    edges = {
      edits = [ ];
      command = "cargo metadata --format-version 1 --no-deps --offline";
    };
    T1 = {
      edits = [ ];
      command = "cargo tree --offline -p sismatic-http-api -e normal,build -i sismatic-core";
    };
    T2 = {
      edits = [ ];
      command = "cargo tree --offline -p sismatic-sync -e normal -i sismatic-core --depth 1";
    };
    M10 = {
      change = "`sismatic-http-api` gains `uuid`";
      edits = [ (dep "sismatic-http-api" "dependencies" "uuid.workspace = true") ];
      command = denyBans;
    };
    M11 = {
      change = "`sismatic-http-api` enables the `actix-web` feature `__compress`";
      edits = [
        {
          file = "crates/sismatic-http-api/Cargo.toml";
          old = "actix-web.workspace = true\n";
          new = ''actix-web = { workspace = true, features = ["__compress"] }'' + "\n";
        }
      ];
      command = denyBans;
    };
    D0 = {
      change = "none";
      edits = [ (withBans dBans) ];
      command = denyBans;
      graph = "M0";
    };
    D0-noself = {
      edits = [ (withBans withoutSelf) ];
      command = denyBans;
    };
    D1 = {
      change = checkRuns.M1.change;
      edits = [ (withBans dBans) ] ++ checkRuns.M1.edits;
      command = denyBans;
      graph = "M1";
    };
    D3 = {
      change = checkRuns.M3.change;
      edits = [ (withBans dBans) ] ++ checkRuns.M3.edits;
      command = denyBans;
      graph = "M3";
    };
    D4 = {
      change = checkRuns.D4g.change;
      edits = [ (withBans dBans) ] ++ checkRuns.D4g.edits;
      command = denyBans;
      graph = "D4g";
    };
    W5d = {
      change = "W5, judged by a cargo-deny ban of `sismatic-http-api` with `wrappers = [\"sismatic-server\"]`";
      edits = checkRuns.W5.edits ++ [
        (withBans [
          {
            crate = "sismatic-http-api";
            wrappers = [ "sismatic-server" ];
            reason = "only the composition root serves HTTP";
          }
        ])
      ];
      command = denyBans;
    };
    P2 = {
      edits = [
        {
          file = "deny.toml";
          old = "allow = []\nexact = true\n";
          new = "allow = []\nexact = true\nskip = []\n";
        }
      ];
      command = denyBans;
    };
    P4 = {
      edits = [
        {
          file = "deny.toml";
          old = "all-features = true";
          new = "all-features = false";
        }
        (dep "sismatic-cli" "dependencies" "pyo3 = { workspace = true, optional = true }")
      ];
      command = denyBans;
    };
    P4b = {
      edits = [ (dep "sismatic-cli" "dependencies" "pyo3 = { workspace = true, optional = true }") ];
      command = denyBans;
    };
  };

  builtOutputs = builtins.mapAttrs (
    name: run:
    cargoRun {
      inherit name;
      tree = treeOf name run.edits;
      inherit (run) command;
      artifacts = run.artifacts or null;
      extraInputs = lib.optionals (lib.hasPrefix "cargo deny" run.command) denyInputs;
    }
  ) builtRuns;

  # The clippy probe: its own workspace, without dependencies.
  probeOutput = cargoRun {
    name = "clippy-probe";
    tree = ./clippy-probe;
    vendor = craneLib.vendorCargoDeps { src = ./clippy-probe; };
    command = "cargo clippy --workspace --all-targets --color never; cargo clippy --version";
  };

  # What the evaluator prints for `lib.head` of an empty list (the kind map's reason).
  noHead = pkgs.runCommand "evidence-K0-nohead" { nativeBuildInputs = [ pkgs.nix ]; } ''
    export HOME=$TMPDIR NIX_STATE_DIR=$TMPDIR/state NIX_LOG_DIR=$TMPDIR/log
    mkdir -p $out
    nix-instantiate --store dummy:// --eval --expr 'builtins.head [ ]' > $out/output 2>&1 || true
  '';

  # ---------------------------------------------------------------- values

  join = lib.concatStringsSep ", ";
  arch = base.arch;
  memberNames = map (m: m.name) base.members;
  dirOf = name: (lib.findFirst (m: m.name == name) null base.members).dir;
  rule1 =
    let
      rules = arch.unreachable or [ ];
    in
    assert lib.assertMsg (builtins.length rules == 1)
      "evidence: the guide describes one reachability rule; Cargo.toml has ${toString (builtins.length rules)}";
    builtins.head rules;

  # M as a successor function on kinds, and its transitive closure M+.
  mSucc = k: arch.kinds.${k}.may-depend-on or [ ];
  mPlus =
    k:
    let
      grow =
        seen:
        let
          next = lib.unique (seen ++ lib.concatMap mSucc seen);
        in
        if builtins.length next == builtins.length seen then seen else grow next;
    in
    grow (mSucc k);
  fromF = lib.sort lib.lessThan (lib.unique (lib.concatMap mPlus rule1.from));
  overlap = lib.concatMap (f: map (g: "${f} -> ${g}") (builtins.filter (g: builtins.elem g (mPlus f)) rule1.to)) rule1.from;

  # Every ordered pair of crates that is not an edge and keeps the graph
  # acyclic, added one at a time as a normal dependency, with the edges that
  # then break the stable-dependencies rule.
  linkingPairs = map (e: "${e.from}>${e.to}") base.linking;
  candidates = lib.concatMap (
    a:
    map (b: { inherit a b; }) (
      builtins.filter (
        b: b != a && !(builtins.elem "${a}>${b}" linkingPairs) && !(builtins.elem a (base.reachable b))
      ) memberNames
    )
  ) memberNames;
  additions = lib.concatMap (
    p:
    let
      g = graphOf [
        {
          file = "${dirOf p.a}/Cargo.toml";
          append = "\n[dependencies.${p.b}]\nworkspace = true\n";
        }
      ];
      broken = g.unstableEdges;
      self = lib.findFirst (u: u.from == p.a && u.to == p.b) null broken;
    in
    lib.optional (broken != [ ]) (
      p
      // {
        breaking = if self != null then null else builtins.head broken;
        allowed = builtins.elem (base.kindOf p.b) (mSucc (base.kindOf p.a));
      }
    )
  ) candidates;

  linesOf = file: builtins.length (lib.splitString "\n" (lib.removeSuffix "\n" (builtins.readFile (repo + "/${file}"))));
  principleLines =
    file:
    let
      ls = lib.splitString "\n" (builtins.readFile (repo + "/${file}"));
      numbered = lib.imap1 (i: l: { inherit i l; }) ls;
    in
    join (map (x: toString x.i) (builtins.filter (x: lib.hasInfix "Principle:" x.l) numbered));

  edgeOf = e: { inherit (e) from to kind; };
  nixList = xs: "[ " + lib.concatMapStringsSep " " builtins.toJSON xs + " ]";
  m1Edge = lib.findFirst (
    e: e.from == "sismatic-http-api" && e.to == "sismatic-core"
  ) (throw "evidence: M1 has no edge") verdicts.M1.graph.internal;
  w4 = verdicts.W4.graph;
  denyToml = builtins.fromTOML (builtins.readFile (repo + "/deny.toml"));

  values = rootValues // {
    crates = toString (builtins.length memberNames);
    kinds = toString (builtins.length base.kindNames);
    internal-edges = toString (builtins.length base.internal);
    rules = toString (builtins.length base.rules);
    manifests = toString (builtins.length memberNames + 1);
    clippy-files = toString (
      builtins.length (builtins.filter (n: builtins.pathExists (repo + "/${dirOf n}/clippy.toml")) memberNames)
    );
    denied-counts = join (
      map (c: "${c} ${toString (builtins.length (base.expectedDenied c))}") (
        builtins.attrNames (arch.port-users or { })
      )
    );
    schema-keys = toString (builtins.length (builtins.attrNames arch));
    schema-key-names = join (builtins.attrNames arch);
    "I:sismatic-store" = base.showI "sismatic-store";
    "I:sismatic-store-memory" = base.showI "sismatic-store-memory";
    "W4:I:sismatic-ingest" = w4.showI "sismatic-ingest";
    "unreachable:from" = join rule1.from;
    "unreachable:to" = join rule1.to;
    "closure:from-F" = join fromF;
    "closure:overlap" = if overlap == [ ] then "empty" else join overlap;
    ordered-pairs = toString (builtins.length memberNames * (builtins.length memberNames - 1));
    sdp-breaking-additions = toString (builtins.length additions);
    "sdp-additions:allowed" = toString (builtins.length (builtins.filter (x: x.allowed) additions));
    "M6:paths" = toString (builtins.length verdicts.M6.graph.pathViolations);
    "E2:paths" = toString (builtins.length verdicts.E2.graph.pathViolations);
    "M7:block-entries" = toString (builtins.length (verdicts.M7.graph.expectedDenied "sismatic-sync"));
    "M1:allowedKinds" = nixList (verdicts.M1.graph.allowedKinds m1Edge);
    in-process-ports = join (builtins.attrNames (arch.in-process-ports or { }));
    deny-banned-crates = join (map (b: b.crate) denyToml.bans.deny);
    crates-without-ban = join (
      lib.sort lib.lessThan (lib.subtractLists (map (b: b.crate) dBans) memberNames)
    );
    "lines:nix/dependency-graph/lib.nix" = toString (linesOf "nix/dependency-graph/lib.nix");
    "lines:nix/dependency-graph/default.nix" = toString (linesOf "nix/dependency-graph/default.nix");
    "lines:nix/dependency-graph" = toString (
      linesOf "nix/dependency-graph/lib.nix" + linesOf "nix/dependency-graph/default.nix"
    );
    "principle-lines:nix/dependency-graph/lib.nix" = principleLines "nix/dependency-graph/lib.nix";
    "principle-lines:crates/sismatic-store/src/outbox.rs" =
      principleLines "crates/sismatic-store/src/outbox.rs";
    "principle-lines:crates/sismatic-sync/src/driver.rs" =
      principleLines "crates/sismatic-sync/src/driver.rs";
    cargo-deny-version = pkgs.cargo-deny.version;
  };

  # ---------------------------------------------------------------- tables

  code = s: "`${s}`";
  short = lib.removePrefix "sismatic-";
  ruleCell = v: if v.ok then "passes" else "rule `${v.rule}`";

  # First line of a verdict's message that names the crate, for the worked example.
  firstLineNaming =
    crate: v:
    let
      ls = builtins.filter (l: lib.hasInfix crate l) (lib.splitString "\n" v.text);
    in
    lib.trim (if ls == [ ] then builtins.head (lib.splitString "\n" v.text) else builtins.head ls);

  tables = {
    instability = {
      header = [
        "Crate"
        "Kind"
        "$C_e$"
        "$C_a$"
        "`I`{.role-instab}"
      ];
      rows = map (n: [
        (code n)
        "`${base.kindOf n}`{.role-kind}"
        (toString (base.ce n))
        (toString (base.ca n))
        (base.showI n)
      ]) (lib.sort (a: b: lib.toLower a < lib.toLower b) memberNames);
    };

    mutations = {
      header = [
        "ID"
        "Change"
        "Caught by"
      ];
      rows =
        map
          (id: [
            id
            checkRuns.${id}.change
            (ruleCell verdicts.${id})
          ])
          [
            "M0"
            "M1"
            "M2"
            "M3"
            "M4"
            "M5"
            "M6"
            "M6b"
            "M7"
            "M8"
          ]
        ++ map
          (id: [
            id
            builtRuns.${id}.change
            "@@verdict:${id}@@"
          ])
          [
            "M9"
            "M10"
            "M11"
            "C1"
          ];
    };

    "bindings:M1" = {
      header = [
        "Role"
        "Nix expression"
        "Value for M1"
      ];
      rows =
        let
          g = verdicts.M1.graph;
        in
        [
          [
            "crate"
            "`e.from`{.role-crate}"
            (code (builtins.toJSON m1Edge.from))
          ]
          [
            "target"
            "`e.to`{.role-target}"
            (code (builtins.toJSON m1Edge.to))
          ]
          [
            "kind"
            "`kindOf e.from`{.role-kind}"
            (code (builtins.toJSON (g.kindOf m1Edge.from)))
          ]
          [
            "kind"
            "`kindOf e.to`{.role-kind}"
            (code (builtins.toJSON (g.kindOf m1Edge.to)))
          ]
          [
            "allowed"
            "`allowedKinds e`{.role-allowed}"
            (code (nixList (g.allowedKinds m1Edge)))
          ]
          [
            "opt"
            "`isException e`{.role-opt}"
            (code (lib.boolToString (g.isException m1Edge)))
          ]
          [
            ""
            "`allowed e`"
            "`${
              lib.boolToString (!(builtins.elem (edgeOf m1Edge) (map edgeOf g.forbidden)))
            }`, so the edge is in `forbidden`"
          ]
        ];
    };

    experiment-d = {
      header = [
        "Run"
        "Change"
        "cargo-deny"
        "kind matrix"
      ];
      rows =
        map
          (id: [
            id
            builtRuns.${id}.change
            "@@deny:${id}@@"
            (ruleCell verdicts.${builtRuns.${id}.graph})
          ])
          [
            "D0"
            "D1"
            "D3"
            "D4"
          ];
    };

    worked = {
      header = [
        "Step"
        "Change"
        "Result"
      ];
      rows =
        map
          (id: [
            id
            checkRuns.${id}.change
            (
              if verdicts.${id}.ok then
                "passes: `${
                  builtins.head (lib.splitString "\n" verdicts.${id}.text)
                }`, `sismatic-ingest` at `I = ${verdicts.${id}.graph.showI "sismatic-ingest"}`{.role-instab}"
              else
                "${ruleCell verdicts.${id}}: `${firstLineNaming "sismatic-ingest" verdicts.${id}}`"
            )
          ])
          [
            "W1"
            "W2"
            "W3"
            "W4"
            "W5"
          ]
        ++ [
          [
            "W5d"
            builtRuns.W5d.change
            "@@deny:W5d@@"
          ]
        ];
    };

    sdp-additions = {
      header = [
        ""
        "Added edge"
        "Kinds"
        "Edge that then has $I(a) < I(b)$"
      ];
      rows = lib.imap1 (i: x: [
        (toString i)
        "`${short x.a}`{.role-crate} → `${short x.b}`{.role-target}"
        "${base.kindOf x.a} → ${base.kindOf x.b}"
        (if x.breaking == null then "the added edge" else "`${short x.breaking.from}` → `${short x.breaking.to}`")
      ]) additions;
    };
  };

  # The rows of the clippy probe: the function each diagnostic points into.
  probeRows = [
    {
      fn = "row_use";
      form = "`use ports::outbox::WriteDrain;`{.role-port}";
    }
    {
      fn = "row_dyn";
      form = "`&dyn WriteDrain`{.role-port} in a signature";
    }
    {
      fn = "row_bound";
      form = "generic bound `T: ports::outbox::WriteDrain`{.role-port}";
    }
    {
      fn = "row_alias";
      form = "alias `ports::outbox::DynWriteDrain`{.role-port}, when the alias is listed";
    }
    {
      crate = "trait-only";
      fn = "row_alias";
      form = "alias `ports::outbox::DynWriteDrain`{.role-port}, when only the trait is listed";
    }
    {
      fn = "row_reexport";
      form = "re-exported path `ports::WriteDrain`{.role-port}";
    }
    {
      fn = "row_impl";
      form = "`impl ports::outbox::WriteDrain for Local`{.role-port}";
    }
    {
      fn = "row_ufcs";
      form = "`<Adapter as ports::outbox::WriteDrain>::claim(a)`{.role-port}";
    }
    {
      fn = "row_glob";
      form = "`use ports::outbox::*;` then `a.claim()` on the adapter";
    }
    {
      crate = "control";
      fn = "row_use";
      form = "the same `use` in a crate without `clippy.toml`, under `cargo clippy --workspace`";
    }
    {
      fn = "row_expect";
      form = "`#[expect(clippy::disallowed_types, reason = ...)]` on the item";
    }
  ];

  # ---------------------------------------------------------------- the kinds figure

  layout = import ./kinds-layout.nix;
  kindNames = base.kindNames;
  devPairs = lib.concatMap (
    k: map (t: "${k}->${t}") (lib.subtractLists (mSucc k) (arch.kinds.${k}.dev-may-depend-on or [ ]))
  ) kindNames;
  mPairs = lib.concatMap (k: map (t: "${k}->${t}") (mSucc k)) (
    lib.remove layout.summarized kindNames
  );
  exceptionPairs = map (x: {
    pair = "${base.kindOf x.from}->${base.kindOf x.to}";
    inherit (x) from to;
  }) (arch.exceptions or [ ]);
  drawn = mPairs ++ devPairs ++ map (x: x.pair) exceptionPairs;
  fromTo =
    pair:
    let
      p = lib.splitString "->" pair;
    in
    {
      a = builtins.elemAt p 0;
      b = builtins.elemAt p 1;
    };
  route =
    pair:
    let
      inherit (fromTo pair) a b;
    in
    layout.routes.${pair} or (
      assert lib.assertMsg (a != b) "evidence: kinds figure: the loop ${pair} needs a route in kinds-layout.nix";
      if layout.bars ? ${b} then "(${a}) -- (${a} |- ${b}.north)" else "(${a}) -- (${b})"
    );
  summarizedRow = mSucc layout.summarized;
  notReached = lib.subtractLists summarizedRow kindNames;
  texEscape = lib.replaceStrings [ "_" ] [ "\\_" ];
  kindsFigure =
    assert lib.assertMsg (
      lib.sort lib.lessThan (builtins.attrNames layout.positions) == lib.sort lib.lessThan kindNames
    ) "evidence: kinds figure: kinds-layout.nix positions must name every kind and no other";
    assert lib.assertMsg (lib.all (r: builtins.elem r drawn) (builtins.attrNames layout.routes))
      "evidence: kinds figure: a route in kinds-layout.nix names no drawn pair: ${
        join (lib.subtractLists drawn (builtins.attrNames layout.routes))
      }";
    ''
      % Generated by docs/units/architecture/evidence/default.nix from
      % [workspace.metadata.architecture] and kinds-layout.nix.
      \providecommand\crn{\ttfamily\mdseries\scriptsize}
      \begin{tikzpicture}[x=0.93cm,
        k/.style={draw=tPurpleD,line width=1.1pt,rounded corners=3pt,align=center,inner sep=3pt,
          font=\ttfamily\bfseries\small,minimum width=27mm},
        m/.style={draw=tGreenD,line width=.6pt,-{Stealth[length=5pt]}},
        d/.style={draw=tOptD,line width=.6pt,dash pattern=on 2.4pt off 1.6pt,-{Stealth[length=5pt]}},
        ]
    ''
    + lib.concatMapStrings (
      k:
      "  \\node[k${
        lib.optionalString (layout.bars ? ${k}) ",minimum width=${layout.bars.${k}}"
      }] (${k}) at (${layout.positions.${k}}) {${k}${
        lib.concatMapStrings (c: "\\\\[-1pt]{\\crn ${texEscape c}}") arch.kinds.${k}.crates
      }};\n"
    ) kindNames
    + lib.concatMapStrings (pair: "  \\draw[m] ${route pair};\n") mPairs
    + lib.concatMapStrings (pair: "  \\draw[d] ${route pair};\n") devPairs
    + lib.concatMapStrings (x: ''
      \draw[d] ${route x.pair};
      \node[anchor=south west,font=\rmfamily\footnotesize,text=tOptD,inner sep=1.5pt] at ${
        layout.exceptionLabels.${x.pair} or "(${(fromTo x.pair).a}.north)"
      } {exception: ${texEscape x.from} $\to$ ${texEscape x.to}};
    '') exceptionPairs
    + ''
      \draw[m] (${layout.summarized}) -- ++(0,-1.15);
      \node[left=4mm of ${layout.summarized},font=\rmfamily\footnotesize,align=right]{${layout.summarized} may depend on every kind\\ except ${
        lib.concatStringsSep ", " (lib.init notReached)
      } and ${lib.last notReached}};
    ''
    + lib.concatMapStrings (
      c: "  \\node[font=\\rmfamily\\itshape\\small,text=tRep] at (${c.x},${layout.columnsY}) {${c.text}};\n"
    ) layout.columns
    + "\\end{tikzpicture}\n";

  # ---------------------------------------------------------------- assembly

  spec = {
    # The check's messages the guide shows; evidence.lua fails on one it
    # does not use, and on one it uses that is missing here.
    evidence =
      lib.genAttrs [
        "M0"
        "M1"
        "M2"
        "M3"
        "M4"
        "M5"
        "M6b"
        "M7"
        "B1"
        "B2"
        "E1"
        "W5"
      ] (id: verdicts.${id}.text)
      // {
        fromtoml = ''
          ${builtins.toJSON arch.kinds.inbound}
          ${builtins.toJSON (arch.exceptions or [ ])}'';
        "W3:manifest-diff" = {
          diff = {
            old = original "Cargo.toml";
            new = (filesOf checkRuns.W3.edits)."Cargo.toml";
          };
        };
        nixpkgs-assertmsg = builtins.readFile (pkgs.path + "/lib/asserts.nix");
      };
    inherit values tables probeRows;
    probeSrc = "${./clippy-probe}";
    lintEdges = lib.sort lib.lessThan (map (e: "${e.from} ${e.to} ${e.kind}") base.internal);
    members = memberNames;
    builds = builtins.mapAttrs (_: d: "${d}") builtOutputs // {
      clippy-probe = "${probeOutput}";
      K0-nohead = "${noHead}";
    };
  };
in
pkgs.runCommand "architecture-evidence"
  {
    nativeBuildInputs = [
      pkgs.python3
      pkgs.diffutils
    ];
    spec = builtins.toJSON spec;
    kinds = kindsFigure;
    passAsFile = [
      "spec"
      "kinds"
    ];
  }
  ''
    mkdir -p $out/figures
    cp $kindsPath $out/figures/kinds.tex
    python3 ${./combine.py} $specPath $out/evidence.json
  ''
