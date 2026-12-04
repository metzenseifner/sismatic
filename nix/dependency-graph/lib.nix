# The rules of the `dependency-graph` check: the workspace's internal
# dependencies, and the store ports each crate may name, against
# `[workspace.metadata.architecture]` in the root Cargo.toml.
#
# Everything here is evaluated, not built: the manifests and the clippy.toml
# files are read with `builtins.fromTOML`, and every rule is a pure function of
# them. The result is data: `rules`, each with a verdict and the message that
# names the crate, the edge and the fix, plus the graph values the rules use.
# `default.nix` turns a failed rule into a failed evaluation; anything that
# shows a rule's message (the architecture guide) calls this file, so the
# check and its documentation print the same text.
#
# Called as `import ./nix/dependency-graph/lib.nix { inherit lib; root = ./.; }`.
# `readFile` and `pathExists` default to the builtins; the architecture guide
# passes its own, which answer for a few files with changed text, to show what
# the rules report for a changed workspace without copying it.
{
  lib,
  root,
  readFile ? builtins.readFile,
  pathExists ? builtins.pathExists,
}:
let
  # ------------------------------------------------------------------ input

  rootManifest = builtins.fromTOML (readFile (root + "/Cargo.toml"));
  arch = rootManifest.workspace.metadata.architecture;

  # Think: a member is a directory; its name comes from its own manifest, because
  # the dependency keys in other manifests use the package name.
  members = map (
    dir:
    let
      manifest = builtins.fromTOML (readFile (root + "/${dir}/Cargo.toml"));
    in
    {
      inherit dir manifest;
      name = manifest.package.name;
    }
  ) rootManifest.workspace.members;

  memberNames = map (m: m.name) members;
  isMember = name: builtins.elem name memberNames;
  dirOfCrate = name: (lib.findFirst (m: m.name == name) null members).dir;

  # ------------------------------------------------------------------ edges

  # Principle: one edge per (from, to, kind) triple (graph theory): Cargo's
  # three dependency tables, and their target-scoped copies, are three edge kinds.
  tablesOf =
    manifest:
    let
      direct = m: [
        {
          kind = "normal";
          deps = m.dependencies or { };
        }
        {
          kind = "dev";
          deps = m.dev-dependencies or { };
        }
        {
          kind = "build";
          deps = m.build-dependencies or { };
        }
      ];
    in
    direct manifest ++ lib.concatMap direct (lib.attrValues (manifest.target or { }));

  # Think: the key is the package name unless `package = "..."` renames it.
  depName = key: spec: if builtins.isAttrs spec && spec ? package then spec.package else key;

  # Think: an optional dependency counts as an edge. A feature can switch it on,
  # so a rule that holds only while a feature is off does not hold.
  edges = lib.unique (
    lib.concatMap (
      m:
      lib.concatMap (
        table:
        lib.mapAttrsToList (key: spec: {
          from = m.name;
          to = depName key spec;
          inherit (table) kind;
        }) table.deps
      ) (tablesOf m.manifest)
    ) members
  );

  # Think: a crate's dev-dependency on itself only switches features on for its
  # own tests, so it is no edge between two crates.
  internal = builtins.filter (e: isMember e.to && e.from != e.to) edges;

  # Think: dev-dependencies do not propagate to dependents, so reachability and
  # instability are computed over normal and build edges only.
  linking = builtins.filter (e: e.kind != "dev") internal;

  showEdge = e: "${e.from} -> ${e.to}${lib.optionalString (e.kind != "normal") " (${e.kind})"}";

  # ------------------------------------------------------------------ kinds

  kindNames = lib.attrNames arch.kinds;

  # Principle: every crate has exactly one kind (a total function κ : crates -> kinds).
  declared = lib.concatMap (
    k:
    map (c: {
      crate = c;
      kind = k;
    }) arch.kinds.${k}.crates
  ) kindNames;
  kindsOfCrate = c: map (d: d.kind) (builtins.filter (d: d.crate == c) declared);
  kindOf = c: lib.head (kindsOfCrate c);

  unkinded = builtins.filter (c: kindsOfCrate c == [ ]) memberNames;
  multiKinded = builtins.filter (c: lib.length (kindsOfCrate c) > 1) memberNames;
  strangers = builtins.filter (d: !(isMember d.crate)) declared;
  # Think: a typo in an allow-list would silently allow nothing, so every kind
  # named on the right-hand side must be declared.
  unknownTargets = lib.concatMap (
    k:
    map (t: "${k} -> ${t}") (
      builtins.filter (t: !(builtins.elem t kindNames)) (
        (arch.kinds.${k}.may-depend-on or [ ]) ++ (arch.kinds.${k}.dev-may-depend-on or [ ])
      )
    )
  ) kindNames;

  # ------------------------------------------------------------------ the matrix

  exceptions = arch.exceptions or [ ];
  isException =
    e: lib.any (x: x.from == e.from && x.to == e.to && (x.kind or "normal") == e.kind) exceptions;

  # Principle: allowed edges are a relation M ⊆ kinds × kinds (order theory); a
  # dev edge may also use `dev-may-depend-on`, a build edge is judged as a normal one.
  allowedKinds =
    e:
    let
      spec = arch.kinds.${kindOf e.from};
    in
    (spec.may-depend-on or [ ]) ++ lib.optionals (e.kind == "dev") (spec.dev-may-depend-on or [ ]);

  allowed = e: builtins.elem (kindOf e.to) (allowedKinds e) || isException e;

  forbidden = builtins.filter (e: !(allowed e)) internal;
  # Think: an exception with no edge behind it is a stale claim, so it fails too.
  staleExceptions = builtins.filter (
    x: !(lib.any (e: x.from == e.from && x.to == e.to && (x.kind or "normal") == e.kind) internal)
  ) exceptions;

  # Think: an empty allow-list prints as a word, so the message never ends mid-sentence.
  showKinds = ks: if ks == [ ] then "(no other workspace crate)" else lib.concatStringsSep ", " ks;

  describeForbidden =
    e:
    let
      k = kindOf e.from;
    in
    "  ${showEdge e}\n"
    + "    ${e.from} is kind `${k}`, ${e.to} is kind `${kindOf e.to}`;"
    + " `${k}` may depend on: ${showKinds (allowedKinds e)}";

  # ------------------------------------------------------------------ reachability

  succ = n: lib.unique (map (e: e.to) (builtins.filter (e: e.from == n) linking));

  # Principle: transitive closure by fixed-point iteration (order theory): add
  # successors until the set stops growing; the graph is finite, so this ends.
  reachable =
    n:
    let
      grow =
        seen:
        let
          next = lib.unique (seen ++ lib.concatMap succ seen);
        in
        if lib.length next == lib.length seen then seen else grow next;
    in
    grow (succ n);

  unreachableRules = arch.unreachable or [ ];
  pathViolations = lib.concatMap (
    rule:
    lib.concatMap (
      c:
      map (t: "  ${c} (${kindOf c}) reaches ${t} (${kindOf t}): ${rule.reason}") (
        builtins.filter (t: builtins.elem (kindOf t) rule.to) (reachable c)
      )
    ) (builtins.filter (c: builtins.elem (kindOf c) rule.from) memberNames)
  ) unreachableRules;

  # ------------------------------------------------------------------ stability

  # Principle: instability I = Ce / (Ce + Ca) (Martin's package principles),
  # with Ce the internal crates a crate depends on and Ca those that depend on it.
  ce = n: lib.length (succ n);
  ca = n: lib.length (builtins.filter (m: builtins.elem n (succ m)) memberNames);

  # Think: compare the two fractions by cross-multiplying, so no float rounding
  # can decide a verdict: I(a) >= I(b) iff Ce_a (Ce_b + Ca_b) >= Ce_b (Ce_a + Ca_a).
  atLeastAsUnstable = a: b: ce a * (ce b + ca b) >= ce b * (ce a + ca a);

  # Principle: stable dependencies (Martin): an edge points toward a crate at
  # least as stable as its source, I(from) >= I(to).
  pairs = lib.unique (map (e: { inherit (e) from to; }) linking);
  unstableEdges = builtins.filter (p: !(atLeastAsUnstable p.from p.to)) pairs;

  # Think: two decimals in integer arithmetic, rounded half up.
  showI =
    n:
    let
      total = ce n + ca n;
      hundredths = if total == 0 then 0 else (200 * ce n + total) / (2 * total);
      pad = s: if lib.stringLength s < 2 then "0${s}" else s;
    in
    "${toString (hundredths / 100)}.${pad (toString (lib.mod hundredths 100))}";

  describeUnstable =
    p:
    "  ${p.from} (I = ${showI p.from}, Ce = ${toString (ce p.from)}, Ca = ${toString (ca p.from)})"
    + " -> ${p.to} (I = ${showI p.to}, Ce = ${toString (ce p.to)}, Ca = ${toString (ca p.to)})";

  padRight = w: s: s + lib.concatStrings (lib.genList (_: " ") (lib.max 0 (w - lib.stringLength s)));
  table = lib.concatMapStrings (
    n:
    "  ${padRight 24 n} ${padRight 14 (kindOf n)}"
    + "  Ce ${toString (ce n)}  Ca ${toString (ca n)}  I ${showI n}\n"
  ) (lib.sort (a: b: lib.lessThan (lib.toLower a) (lib.toLower b)) memberNames);

  # ------------------------------------------------------------------ ports

  ports = arch.ports or { };
  portUsers = arch.port-users or { };
  allPortPaths = lib.sort lib.lessThan (lib.concatLists (lib.attrValues ports));

  portsKinds = [ "ports" ];
  # Think: adapters implement every port and the root wires them, so neither
  # is limited to a subset.
  unlimitedKinds = [
    "ports"
    "store-adapter"
    "root"
  ];

  # Principle: interface segregation (SOLID): every crate that depends on the
  # store and neither implements nor wires it names its own ports.
  mustBeListed = lib.unique (
    map (e: e.from) (
      builtins.filter (
        e:
        e.kind == "normal"
        && builtins.elem (kindOf e.to) portsKinds
        && !(builtins.elem (kindOf e.from) unlimitedKinds)
      ) internal
    )
  );
  unlistedUsers = builtins.filter (c: !(portUsers ? ${c})) mustBeListed;
  strangerUsers = builtins.filter (c: !(isMember c)) (lib.attrNames portUsers);
  unknownPorts = lib.concatLists (
    lib.mapAttrsToList (
      c: ps: map (p: "${c}: ${p}") (builtins.filter (p: !(ports ? ${p})) ps)
    ) portUsers
  );

  # Think: the deny list is the complement of the allow list, so a port added
  # later is denied to every crate that does not name it.
  expectedDenied =
    c:
    lib.sort lib.lessThan (
      lib.subtractLists (lib.concatMap (p: ports.${p} or [ ]) portUsers.${c}) allPortPaths
    );

  clippyFile = c: root + "/${dirOfCrate c}/clippy.toml";
  actualDenied =
    c:
    if pathExists (clippyFile c) then
      lib.sort lib.lessThan (
        map (d: d.path) ((builtins.fromTOML (readFile (clippyFile c))).disallowed-types or [ ])
      )
    else
      null;

  clippyBlock =
    c:
    "disallowed-types = [\n"
    + lib.concatMapStrings (
      p:
      "  { path = \"${p}\", reason = \"${c} may name only: ${
          lib.concatStringsSep ", " portUsers.${c}
        }\" },\n"
    ) (expectedDenied c)
    + "]";

  clippyMismatches = lib.concatMap (
    c:
    let
      want = expectedDenied c;
      have = actualDenied c;
    in
    if have == null then
      [ "  ${dirOfCrate c}/clippy.toml is missing. Write:\n${clippyBlock c}" ]
    else if have != want then
      [
        (
          "  ${dirOfCrate c}/clippy.toml disagrees with port-users.${c}\n"
          + "    missing: ${lib.concatStringsSep ", " (lib.subtractLists have want)}\n"
          + "    extra:   ${lib.concatStringsSep ", " (lib.subtractLists want have)}\n"
          + "  Replace its disallowed-types with:\n${clippyBlock c}"
        )
      ]
    else
      [ ]
  ) (builtins.filter isMember (lib.attrNames portUsers));

  # ------------------------------------------------------------------ in-process ports

  # Think: a path's first segment names its crate, with `_` for `-`.
  crateOfPath = p: lib.replaceStrings [ "_" ] [ "-" ] (lib.head (lib.splitString "::" p));
  strangerInProcess = builtins.filter (p: !(isMember (crateOfPath p))) (
    lib.attrNames (arch.in-process-ports or { })
  );

  # ------------------------------------------------------------------ messages

  # Think: each message is a function of the violations it reports, so the
  # check and the guide that quotes it cannot print different text.
  lines = lib.concatStringsSep "\n";
  where = "[workspace.metadata.architecture] in Cargo.toml";

  messages = {
    kinds =
      {
        unkinded,
        multiKinded,
        strangers,
        unknownTargets,
      }:
      ''
        ${where} does not give every member exactly one kind.
          members with no kind:        ${lib.concatStringsSep ", " unkinded}
          members with several kinds:  ${lib.concatStringsSep ", " multiKinded}
          listed crates that are not members: ${lib.concatStringsSep ", " (map (d: d.crate) strangers)}
          allow-lists naming an undeclared kind: ${lib.concatStringsSep ", " unknownTargets}
        Add a new crate to the `crates` list of the kind that describes it.
      '';

    forbidden = forbidden: ''
      Internal dependencies that ${where} does not allow:
      ${lines (map describeForbidden forbidden)}
      Either remove the dependency, move the code it needs to a crate of an allowed
      kind, or, when the edge is deliberate, add it to `exceptions` with a reason.
    '';

    staleExceptions = staleExceptions: ''
      Exceptions in ${where} that no manifest uses any more:
      ${lines (map (x: "  ${x.from} -> ${x.to} (${x.kind or "normal"}): ${x.reason}") staleExceptions)}
      Delete them, so the list keeps naming only edges that exist.
    '';

    unreachable = pathViolations: ''
      Reachability rules in ${where} are broken, counting transitive paths:
      ${lines pathViolations}
      Find the edge that opens the path with `cargo tree -p <crate> -e normal,build -i <target>`.
    '';

    stability = unstableEdges: ''
      Dependencies that point toward a less stable crate (stable dependencies
      principle, I = Ce / (Ce + Ca)):
      ${lines (map describeUnstable unstableEdges)}
      A crate others rest on should not rest on a crate that changes more freely.
      Invert the dependency through a port, or move the needed code down.
      Current values:
      ${table}'';

    portUsers =
      {
        unlistedUsers,
        strangerUsers,
        unknownPorts,
      }:
      ''
        `port-users` in ${where} is incomplete:
          crates that depend on the store but name no ports: ${lib.concatStringsSep ", " unlistedUsers}
          entries that are not members: ${lib.concatStringsSep ", " strangerUsers}
          ports that are not declared under `ports`: ${lib.concatStringsSep ", " unknownPorts}
      '';

    clippy = clippyMismatches: ''
      A crate's clippy.toml does not deny exactly the ports its `port-users` entry
      leaves out:
      ${lines clippyMismatches}
    '';

    inProcessPorts = strangerInProcess: ''
      `in-process-ports` in ${where} names ports of crates that are not members:
        ${lib.concatStringsSep ", " strangerInProcess}
    '';

    passed = ''
      Internal dependency graph: ${toString (lib.length internal)} edges, ${toString (lib.length members)} crates, all allowed.
      Instability I = Ce / (Ce + Ca), normal and build edges:
      ${table}'';
  };

  # ------------------------------------------------------------------ rules

  # Think: the order is the order of the report; `default.nix` stops at the
  # first failed rule, so a rule that needs every crate to have a kind comes
  # after the rule that checks it.
  rules = [
    {
      name = "kinds";
      ok = unkinded == [ ] && multiKinded == [ ] && strangers == [ ] && unknownTargets == [ ];
      message = messages.kinds {
        inherit
          unkinded
          multiKinded
          strangers
          unknownTargets
          ;
      };
    }
    {
      name = "forbidden";
      ok = forbidden == [ ];
      message = messages.forbidden forbidden;
    }
    {
      name = "stale-exceptions";
      ok = staleExceptions == [ ];
      message = messages.staleExceptions staleExceptions;
    }
    {
      name = "unreachable";
      ok = pathViolations == [ ];
      message = messages.unreachable pathViolations;
    }
    {
      name = "stability";
      ok = unstableEdges == [ ];
      message = messages.stability unstableEdges;
    }
    {
      name = "port-users";
      ok = unlistedUsers == [ ] && strangerUsers == [ ] && unknownPorts == [ ];
      message = messages.portUsers { inherit unlistedUsers strangerUsers unknownPorts; };
    }
    {
      name = "clippy";
      ok = clippyMismatches == [ ];
      message = messages.clippy clippyMismatches;
    }
    {
      name = "in-process-ports";
      ok = strangerInProcess == [ ];
      message = messages.inProcessPorts strangerInProcess;
    }
  ];
in
{
  inherit
    arch
    members
    edges
    internal
    linking
    kindNames
    kindsOfCrate
    kindOf
    allowedKinds
    isException
    reachable
    ce
    ca
    showI
    table
    forbidden
    pathViolations
    unstableEdges
    expectedDenied
    clippyBlock
    messages
    rules
    ;
  # The rules that fail, in report order; empty when the workspace conforms.
  failures = builtins.filter (r: !r.ok) rules;
}
