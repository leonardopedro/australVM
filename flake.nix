{
  description = "Systems language with linear types and capability-based security.";

  # nixos-unstable: the cranelift JIT bridge (cranelift 0.131) needs a rustc
  # newer than nixos-23.05 ships, and the bridge .so / OCaml toolchain must
  # share a glibc so OCaml test binaries can load the .so at runtime. The
  # 23.05 pin (glibc 2.37) cannot load a .so built on a modern host.
  # velysterm/unfer's flakes follow the same nixos-unstable convention.
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  inputs.utils.url = "github:numtide/flake-utils";

  # The Lean toolchain the RV64 model is written against, pinned separately
  # from the channel. nixos-unstable has moved to Lean 4.35, whose compiler
  # refuses `LeanRV64D.Defs.instruction` — "tag for constructor '…VIMCTYPE' is
  # too big, this is a limitation of the current runtime" (`LeanMaxCtorTag` is
  # 243 and that constructor's index is past it with a boxed field) — while
  # opencompl/sail-riscv-lean still targets `leanprover/lean4:v4.29.0` and has
  # not ported the model. This input is the revision of this channel that ships
  # Lean 4.30.0, so the rest of the flake can move without moving the model.
  # b3756f02f9c1ea1 is the channel revision this repo locked before the bump;
  # the same revision gives the same Lean store path, so the model and the
  # exporter stay cached. `packages.lean4export`'s tag must equal this Lean's
  # version (docs/lean4mm0.md §5).
  inputs.nixpkgs-lean.url =
    "github:NixOS/nixpkgs/34ab99075ac4f7e40cf037eef32cb1c360bb85e9";

  outputs = { self, nixpkgs, nixpkgs-lean, utils }:
    utils.lib.eachDefaultSystem (system:
      let
        pkgs = nixpkgs.legacyPackages.${system};
        # Lean 4.30.0 from the pinned channel; see the `nixpkgs-lean` input for
        # why it does not follow `nixpkgs`.
        lean = (import nixpkgs-lean { inherit system; }).lean4;
        # Why3 toolchain, imported from this same channel so `pkgs.why3` is the
        # *same store path* ../unfer resolves (see the note on the input below).
        # `allowUnfree` is scoped to this import and only because alt-ergo is
        # unfree in nixpkgs — unfer already sets it repo-wide for CUDA, so the two
        # projects use the same prover rather than one real and one free variant.
        pkgsWhy3 = import nixpkgs {
          system = system;
          config.allowUnfree = true;
        };
        buildInputs = with pkgs; [
          # General
          gmp
          python311

          # The hermetic bootstrap chain (scripts/pkg-bootstrap-chain) unpacks
          # its four pinned sources, two of them `.tar.bz2`. Nix's GNU tar
          # spawns `lbzip2` for those, and a host profile that happens to have
          # it is not the shell: the scheduled job runs `nix develop -c` on a
          # runner where it is absent, and the chain then dies inside `tar`
          # with "lbzip2: Cannot exec" before the first stage runs. `bzip2`
          # alone does not satisfy tar's first choice, so both are here.
          lbzip2
          bzip2

          # Tooling
          ocamlPackages.ocaml
          ocamlPackages.dune_3
          ocamlPackages.findlib
          ocamlPackages.odoc

          # Rust toolchain for the cranelift JIT bridge ("make bridge"
          # rebuilds safestos/cranelift against this environment's glibc).
          #
          # `clippy` and `rustfmt` belong here for the same reason `mm0` does:
          # they are not implied by `cargo`, so without them they come from the
          # host profile. `rustc`/`cargo` resolve to this shell's 1.99.1 while a
          # profile `clippy-driver` is whatever the host last installed (1.99.0
          # measured 2026-11-26), and the two cannot read each other's rmeta —
          # `cargo clippy` then fails with `E0514: found crate … compiled by an
          # incompatible version of rustc`, which reads as a broken checkout.
          rustc
          cargo
          clippy
          rustfmt

          # The frozen MM0 toolchain (packages.mm0 below). The gate's PC05a/
          # PC05b replays need `mm0-rs`/`mm0-c`, and a host profile that happens
          # to carry them is not the shell: a gap there would describe the
          # machine, not this checkout.
          self.packages.${system}.mm0

          # OCaml libraries
          ocamlPackages.yojson
          ocamlPackages.ppx_deriving
          ocamlPackages.ounit2
          ocamlPackages.menhir
          ocamlPackages.sexplib
          ocamlPackages.ppx_sexp_conv
          ocamlPackages.zarith
          # `digestif` is a *virtual* OCaml library — its `dune-package` says
          # `(requires eqaf)`, and eqaf 0.10 supplies the constant-time
          # primitives it is built on.
          # `dune build @runtest` pulls digestif in (through the hash helpers),
          # so this entry is load-bearing for the suite and not just for the
          # library build: without a shell that carries it, dune stops at
          # `File …/site-lib/digestif/dune-package, line 150: Error: Library
          # "eqaf" not found` — three levels from the cause, because the
          # missing thing is the transitive dep's findlib path, not digestif.
          # nixpkgs propagates eqaf with digestif, so this one entry is
          # enough; do not hand-assemble OCAMLPATH around it (an OCAMLPATH
          # built from a subset of store paths reproduces the same error for
          # reasons the message cannot show).
          ocamlPackages.digestif

          # Why3 verification engine (docs/LIQUID.md §2.3).
          #
          # SHARED TOOLCHAIN with ../unfer (S36 there, L5/L10 here). Both repos
          # run `why3 prove` as a subprocess over `.mlw` files, so they must be
          # the same *version*, not merely the same package: the two repos'
          # stdlib assumptions differ between releases, and `lib/why3_plugin/
          # unfer_ocaml.drv` is a concrete case — it maps `bool.Bool`'s `=`,
          # which exists in 1.8.x and does not in 1.6.0, so extraction fails on
          # the older engine while still exiting 0.
          #
          # This side is on nixos-unstable (why3 1.8.2); unfer takes that same
          # channel for `why3`/`alt-ergo` only, since its base channel is
          # 23.05 for CUDA. One build, one version, one `~/.why3.conf`.
          # **Changing the version here means changing it there.**
          #
          # LiquidWhy3 shells out to `why3 prove`, and before this the engine was
          # simply absent, so `LiquidWhy3.prove` took its structured-skip path
          # and every emitted `.mlw` went unchecked. That is the safe direction
          # — under-claiming leaves an obligation to prove later — but it also
          # means a *wrong* `.mlw` was indistinguishable from an unproved one:
          # nothing could tell "the prover said no" from "there was no prover".
          # Having the engine is what let L10's emitted theory be validated
          # rather than pinned as a golden and hoped over.
          pkgsWhy3.why3

          # The prover `LiquidWhy3.prove` asks for. `why3` alone is not enough:
          # `why3 prove -P alt-ergo` resolves the prover through Why3's own
          # config (~/.why3.conf), which maps the *name* to a binary on PATH.
          # Without the binary on PATH the invocation reports "No prover
          # corresponds to alt-ergo" and — note — still exits 0, so a missing
          # prover looks exactly like a successful one to any caller that only
          # checks the exit status.
          pkgsWhy3.alt-ergo

          # The prover behind the one gate that must *prove*, not merely
          # parse: `why3 prove -P z3 lib/liquid/golden/vc-fold-premises.mlw`
          # (scripts/verify-invariants, the fold golden). z3 is free and a
          # cache fetch — unlike alt-ergo it cannot take the engine down with
          # it — and it comes from the same channel as why3 above, so driver
          # and prover versions move together. Registration is host state:
          # `why3 config detect` records the absolute path in ~/.why3.conf,
          # after which PATH is irrelevant (an unregistered prover is a gap,
          # not a failure, in that gate).
          pkgsWhy3.z3
        ];

        # GHC environment for building mm0-hs' from-mm path (shared with the
        # mm0-from-mm package below and its devShell).
        #
        # `dynamic-mvector` (a dep of mm0-hs' Compiler.Env, which the from-mm
        # closure reaches through the elaborator) carries an unconditional
        # `broken = true` in hackage-packages.nix with no configuration-nix
        # rationale — a blanket mark, not a recorded build failure. Clear the
        # flag locally; if the build itself fails against vector-0.13 the
        # failure surfaces here instead of at eval time.
        ghcPkgs = pkgs.haskellPackages.override {
          overrides = self: super: {
            dynamic-mvector = super.dynamic-mvector.overrideAttrs (old: {
              meta = (old.meta or { }) // { broken = false; };
              # The actual configure failure: `primitive >=0.5 && <0.7`
              # against primitive-0.9. Nothing else in the package is
              # version-pinned, and the module only uses stable
              # MutVar/MVector APIs, so drop the stale upper bound.
              postPatch = (old.postPatch or "") + ''
                sed -i 's/primitive >=0\.5 && <0\.7/primitive >=0.5/' *.cabal
              '';
            });
          };
        };
        ghcEnv = ghcPkgs.ghcWithPackages (p: with p; [
          mtl binary array data-default utf8-string bytestring containers
          transformers split megaparsec prettyprinter filepath word8 text
          text-builder vector vector-algorithms async async-pool stm hashable
          dynamic-mvector data-reify unordered-containers directory time aeson
        ]);

        # E0/E5's Sweet Egison reference half. `PLAN_egison.md` pins the
        # comparator to sweet-egison 0.1.2.1 on GHC 9.10.3 with `-O2`, and
        # `docs/data/egison/benchmark_manifest.json` records that pin; the
        # channel's `haskell.packages.ghc9103` is exactly that compiler, and
        # moving `nixpkgs` is what would move it. The comparator is kept out of
        # `ghcEnv` on purpose: nothing in the from-mm/MM0 path needs Egison, and
        # folding it in would make the mm0 shell carry an unused package set.
        egisonPkgs = pkgs.haskell.packages.ghc9103;
        egisonGhc = egisonPkgs.ghcWithPackages (p: [
          p.sweet-egison
          p.containers
        ]);

      in {
        packages.default = pkgs.stdenv.mkDerivation {
          pname = "austral";
          version = "0.2.0";
          src = ./.;
          installFlags = [ "PREFIX=$(out)" ];
          inherit buildInputs;
        };

        # The Why3 engine on its own, installable without the devShell:
        #
        #     nix build .#why3        # or: nix profile install .#why3
        #
        # This exists because the devShell is all-or-nothing: it carries
        # alt-ergo alongside why3, alt-ergo is unfree, and on some hosts its
        # build fails — which then takes the *engine* down with it, even though
        # `why3 prove --type-only` (the gate in scripts/verify-invariants that
        # needs no prover) needs only why3. Splitting the output means the
        # engine is installable by itself, and the prover by itself, rather
        # than both or neither.
        #
        # Same store path as the devShell's entry (`pkgsWhy3.why3`, why3
        # 1.8.2): the version is pinned by this flake, not by the host.
        packages.why3 = pkgsWhy3.why3;

        # The prover `LiquidWhy3.prove` names with `-P alt-ergo`. Separate for
        # the reason above (unfree; its build is the one that fails); install
        # it when the host can build it, and the `Liquid golden Why3 parse
        # check` gap in scripts/verify-invariants closes with it.
        packages.alt-ergo = pkgsWhy3.alt-ergo;

        # The prover behind `scripts/verify-invariants`' full validity check of
        # `lib/liquid/golden/vc-fold-premises.mlw`. Exposed for the same reason
        # as the two above: the devShell is all-or-nothing and unbuildable on
        # this aarch64 host (alt-ergo), but z3 alone is a free cache fetch.
        # Same channel as why3/alt-ergo, so driver and prover versions move
        # together; `why3 config detect` records it in ~/.why3.conf.
        packages.z3 = pkgsWhy3.z3;

        # The Sweet Egison comparator (`scripts/egison-compare`): the frozen
        # E5 workloads expressed with sweet-egison's matchers, built with the
        # pinned GHC/flags so the reference side is reproducible instead of a
        # host store path. The manifest and the Haskell source both name the pin;
        # `scripts/egison-compare` compares the workload checksums, and
        # `packages.egison-comparator` is the binary that makes the differential
        # and timing job runnable without a GHC in the host profile.
        #
        #     nix build .#egison-comparator
        #     nix develop .#egison -c scripts/egison-compare --require
        packages.egison-comparator = pkgs.stdenv.mkDerivation {
          pname = "egison-comparator";
          version = "0.1.0";
          # Only the comparator source: the workload list is compiled in, and a
          # `src = ./.` here would copy the whole worktree (including build
          # directories) before compiling one module.
          src = ./examples/egison/comparator;
          nativeBuildInputs = [ egisonGhc ];
          buildPhase = ''
            runHook preBuild
            ghc -O2 -package sweet-egison -package containers \
              EgisonComparator.hs -o egison-comparator
            runHook postBuild
          '';
          installPhase = ''
            runHook preInstall
            install -Dm755 egison-comparator $out/bin/egison-comparator
            runHook postInstall
          '';
        };

        # The frozen MM0 toolchain — the Phase-D root of trust
        # (docs/lean4mm0.md §5, CI `phase-d` job): `mm0-rs` elaborates the
        # generated `.mm1` proofs into an `.mmb`, and `mm0-c` — one C file,
        # no dependencies — re-verifies that binary against the `.mm0` spec.
        # Pinned to the *same* digama0/mm0 commit the CI job checks out, so
        # the local `scripts/lean2mm0 verify` and the CI gate run byte-identical
        # verifiers:
        #
        #     nix build .#mm0          # or: nix profile install .#mm0
        #
        # mm0-rs builds with cargo's default features exactly like CI's
        # `cargo install --path mm0-rs`; mm0-c is compiled with the same
        # one-line gcc invocation CI uses (mm0-c/make.sh's non-PGO variant).
        packages.mm0 = pkgs.rustPlatform.buildRustPackage {
          pname = "mm0";
          version = "0.1.0-unstable-2026-09-30";
          src = pkgs.fetchFromGitHub {
            owner = "digama0";
            repo = "mm0";
            rev = "0d414c0bfdaaeb7fea571895127abc1fa5a3d956";
            hash = "sha256-EIzcXTX6bqhq/IRCDRvHcuXDuKashy+a1p7taUsunBw=";
          };
          # Cargo.toml/Cargo.lock live in mm0-rs/ (a workspace root); the
          # build and the vendored deps both root there.
          cargoRoot = "mm0-rs";
          buildAndTestSubdir = "mm0-rs";
          cargoHash = "sha256-LgqCWvQHPbV/sa5F37kbi3F4DRDewN0ifdAyoBL7ig8=";
          postBuild = ''
            gcc mm0-c/main.c -O2 -o mm0-c-verifier
          '';
          postInstall = ''
            install -Dm755 mm0-c-verifier $out/bin/mm0-c
          '';
        };

        # `from-mm` — the Metamath → MM0/MMB translator from the mm0 repo
        # (mm0-hs, digama0/mm0, same pinned commit as packages.mm0), built
        # with only the from-mm dependency closure: the LSP server modules
        # (haskell-lsp, lens, hslogger) are unreachable from a from-mm-only
        # driver, so the ancient lsp stack is not needed. One derivation,
        # pinned sources, no network at build time:
        #
        #     nix build .#mm0-from-mm
        #
        packages.mm0-from-mm =
          let
            mm0Src = pkgs.fetchFromGitHub {
              owner = "digama0";
              repo = "mm0";
              rev = "0d414c0bfdaaeb7fea571895127abc1fa5a3d956";
              hash = "sha256-EIzcXTX6bqhq/IRCDRvHcuXDuKashy+a1p7taUsunBw=";
            };
          in pkgs.stdenv.mkDerivation {
            pname = "mm0-from-mm";
            version = "0.1.0-unstable-2026-09-30";
            src = mm0Src;
            sourceRoot = "source/mm0-hs";
            nativeBuildInputs = [ ghcEnv pkgs.alex pkgs.happy ];
            # A from-mm-only driver: the stock Main.hs imports MM0.Server
            # (LSP), which this build deliberately excludes.
            #
            # mm0-hs targets the GHC/text/mtl era it was written for; this
            # patch ports it to the toolchain above (mtl 2.3 no longer
            # re-exports Control.Monad, text dropped Text.Builder,
            # hashable added an Eq superclass, plus the four default-
            # extensions package.yaml used to supply). Verified by building
            # the same tree with ghc --make (see devShells.mm0hs).
            buildPhase = ''
              runHook preBuild
              patch -p1 < ${./mm0/from-mm-compat.patch}
              cat > Main.hs <<'EOF'
              module Main (main) where
              import System.Environment
              import System.Exit
              import MM0.FromMM
              main :: IO ()
              main = getArgs >>= \case
                "from-mm" : rest -> fromMM rest
                "show-bundled" : rest -> showBundled rest
                _ -> die "mm0-from-mm: usage: mm0-from-mm from-mm MM-FILE [-o MM0-FILE MMU/MMB-FILE]"
              EOF
              ghc -O2 --make -isrc -outputdir .ghc-out \
                -XFlexibleContexts -XLambdaCase -XOverloadedStrings -XTupleSections \
                Main.hs -o mm0-from-mm
              runHook postBuild
            '';
            installPhase = ''
              runHook preInstall
              install -Dm755 mm0-from-mm $out/bin/mm0-from-mm
              runHook postInstall
            '';
          };

        # Lean 4, for W9.1 (PLAN_sota_kernel_verification.md §4b): the ISA model
        # must be *converted from an existing formalization*, not authored here,
        # and the candidates are Lean 4 projects. The host has no `lean`/`lake`
        # (measured 2026-11-14: `command -v lean lake elan` finds nothing), so the
        # toolchain comes from this flake like dune does, and only when asked for:
        #
        #     nix develop .#lean            # lean + lake + lean4export on PATH
        #     nix build .#lean4export       # just the exporter
        #
        # `lean` and `lean4export` are the *same* upstream version by
        # construction: `lean4export`'s tag matches `lean.version` as this flake
        # pins it (4.30.0 from `nixpkgs-lean`, not the channel's 4.35.0), because
        # an exporter that disagrees with the elaborator's format produces
        # NDJSON the consumer cannot read, and it fails far from the cause.
        # Moving `nixpkgs-lean` renames the tag here too — the `lean4export`
        # build is what tells you.
        packages.lean = lean;

        packages.lean4export = pkgs.stdenv.mkDerivation {
          pname = "lean4export";
          version = lean.version;
          src = pkgs.fetchFromGitHub {
            owner = "leanprover";
            repo = "lean4export";
            rev = "a3e35a584f59b390667db7269cd37fca8575e4bf"; # tag v4.30.0
            # Re-pinned 2026-11-18: the previous hash no longer matched the
            # tree GitHub serves for this rev. Checked before updating — the
            # tag still resolves to the same commit, a fresh `git archive` of
            # it is byte-identical to the tarball, and its `lean-toolchain`
            # still says v4.30.0, so this is a stale pin, not new content.
            hash = "sha256-kg0XW1HTJplBHznI4FM9KxSZIuQ/5P0IILp3FjDRXJA=";
          };
          nativeBuildInputs = [ lean ];
          # `lake` reads `lean-toolchain` and, under elan, would insist on
          # fetching exactly that release. Here the toolchain is the one in the
          # store, so the pin is redundant and only makes lake look for a
          # download it cannot perform; removing it builds against
          # `lean`, which is the same version the file names.
          postPatch = ''
            rm -f lean-toolchain
          '';
          buildPhase = ''
            runHook preBuild
            export HOME=$TMPDIR
            lake build
            runHook postBuild
          '';
          installPhase = ''
            runHook preInstall
            install -Dm755 .lake/build/bin/lean4export $out/bin/lean4export
            runHook postInstall
          '';
        };

        devShells.default = pkgs.mkShell {
          inherit buildInputs;
        };

        # The OCaml side of the tree — `make all`, `make test`, the CPS/JIT
        # paths — needs no prover, and on an aarch64 host the prover half cannot
        # be realized at all: this channel's alt-ergo fails inside its *own*
        # build (ocamlopt reports `I/O error: as --debug-prefix-map …`, so no
        # assembler is reachable in that sandbox), which makes `nix develop`
        # refuse to produce any shell — including the one `make test` needs.
        # This shell is the same nixpkgs, the same OCaml, minus why3/alt-ergo/z3,
        # so it differs from `default` only in what it leaves out.
        #
        # What is lost here: `LiquidWhy3.prove` finds no prover and takes its
        # structured-skip path, so the `.mlw` goldens that
        # `scripts/verify-invariants` discharges with why3/z3 are not proved in
        # this shell. Use `devShells.default` for anything that must *prove*, and
        # this one for anything that must *build* on a host where the prover
        # package is unbuildable.
        devShells.ocaml = pkgs.mkShell {
          buildInputs = with pkgs; [
            gmp
            python311
            # The bootstrap chain's `.tar.bz2` sources (see the note on
            # `buildInputs` above): this shell runs the chain too.
            lbzip2
            bzip2
            # Same toolchain as `default`: clippy/rustfmt pinned to this
            # shell's rustc, not to a host profile's (see the note there).
            rustc
            cargo
            clippy
            rustfmt
            ocamlPackages.ocaml
            ocamlPackages.dune_3
            ocamlPackages.findlib
            ocamlPackages.odoc
            ocamlPackages.yojson
            ocamlPackages.ppx_deriving
            ocamlPackages.ounit2
            ocamlPackages.menhir
            ocamlPackages.sexplib
            ocamlPackages.ppx_sexp_conv
            ocamlPackages.zarith
            # Required for the same reason as the entry of the same name in
            # `buildInputs`: digestif is virtual and `dune build @runtest`
            # resolves it, with its propagated `eqaf`, only from a shell that
            # lists it. Measured 2026-12-09 on this aarch64 host:
            # `nix develop .#ocaml -c dune build @runtest` → exit 0, 42 test
            # executables, 448 tests.
            ocamlPackages.digestif
            # The MM0 replay (PC05a/PC05b, Phase D, W2…): this shell has no
            # prover, so it must carry the verifier explicitly rather than
            # inherit one from a host profile.
            self.packages.${system}.mm0
          ];
        };

        # W9.1's toolchain, deliberately separate from `.ocaml` and `default`:
        # nothing in the OCaml build needs Lean, and a shell that carried both
        # would make Lean's 4.35.0 store closure mandatory for `make test`.
        # The external ISA model W9.1 converts (`PLAN_sota_kernel_verification.md`
        # §W9.1: "convert, do not author"): opencompl/riscv-lean's bitblastable
        # RV64 operation semantics, pinned by commit, fetched rather than
        # vendored so the conversion's input has a name and a digest.
        #
        # Only `RISCV/Instructions.lean` is shipped, and that is deliberate: it
        # is the one file in that repo with **no imports**. The default target
        # imports `RISCV.SailToRV64`, whose lake dependency `Lean_RV64D` is a
        # git dependency at `rev = "main"` — unpinnable as a flake input and
        # un-fetchable from inside a sandbox. Measured 2026-11-14: the single
        # file elaborates under this flake's Lean 4.30.0 in 2.2 s even though
        # the repo's `lean-toolchain` names 4.32.2; the version gap lives in
        # BitVec APIs this file does not touch.
        #
        #     nix develop .#lean -c env | grep RISCV_MODEL
        #     scripts/rv64-model-mm0            # convert + mm0-c
        packages.riscv-lean = pkgs.stdenvNoCC.mkDerivation {
          pname = "riscv-lean";
          version = "ccdfd676";
          src = pkgs.fetchFromGitHub {
            owner = "opencompl";
            repo = "riscv-lean";
            rev = "ccdfd67647b334a830e220c4caef0f067cd9e15c";
            hash = "sha256-SaV/eT7LUbcrKut4R0KbG503t2jVj/8jXCjDFHEagCg=";
          };
          dontBuild = true;
          installPhase = ''
            runHook preInstall
            install -Dm644 RISCV/Instructions.lean \
              $out/share/riscv-lean/RISCV/Instructions.lean
            runHook postInstall
          '';
        };

        # `python3` and the MM0 pair are here because the one job this shell
        # exists for (`scripts/rv64-model-mm0`, W9.1) needs all four tools on
        # one PATH — a conversion that half-runs is the failure mode the plan
        # forbids reporting as a gap.
        # The memory half of the ISA model. `RISCV/Instructions.lean` above is
        # ALU/M/B only; loads and stores are in the Sail-generated RV64 model the
        # repo depends on (`Lean_RV64D`, pinned by the workspace's own
        # `lake-manifest.json` at 11d8fa2, which itself requires `lean-sail` at
        # 0794631). Those two are fetched here and built into oleans, because
        # `lean4export` takes a module *name* and needs its imports compiled.
        #
        # Upstream's lakefile asks for `rev = "main"`; the manifest is the lock,
        # and these two hashes are that lock. `lean-toolchain` and
        # `lake-manifest.json` are removed and the git requirement is rewritten
        # as a path requirement, so the build is offline: no Lake update, no
        # toolchain download, and the flake's Lean 4.30.0 compiles sources the
        # repo wrote for 4.29.0 (measured 2026-11-14: 124 oleans in 27m50s).
        #
        #     nix develop .#lean -c env | grep RISCV_MEMORY_MODEL
        #     scripts/rv64-model-mm0        # converts execute_LOAD/execute_STORE
        packages.sail-lean = pkgs.fetchFromGitHub {
          owner = "rems-project";
          repo = "lean-sail";
          rev = "079463134b9c50450b8393e1566a09fc492a34d9";
          hash = "sha256-yCbITYkwctZcGFcdmWqtd7NPbvp5VVVBsjec78ZSkaU=";
        };

        packages.sail-riscv-lean = pkgs.stdenvNoCC.mkDerivation {
          pname = "sail-riscv-lean";
          version = "11d8fa21";
          src = pkgs.fetchFromGitHub {
            owner = "opencompl";
            repo = "sail-riscv-lean";
            rev = "11d8fa212a60c05dcc9fe5db925dd4d06dad65b5";
            hash = "sha256-Je5Se3dhdHdEccb5b9ssLndIaCNZu2wBSjFXXjfJSpM=";
          };
          nativeBuildInputs = [ lean ];
          dontConfigure = true;
          buildPhase = ''
            runHook preBuild
            ws=$NIX_BUILD_TOP/ws
            mkdir -p "$ws"
            cp -r ${self.packages.${system}.sail-lean} "$ws/sail"
            cp -r . "$ws/model"
            chmod -R u+w "$ws"
            rm -f "$ws"/sail/lean-toolchain "$ws"/sail/lake-manifest.json \
                  "$ws"/model/lean-toolchain "$ws"/model/lake-manifest.json
            cat > "$ws/model/lakefile.toml" <<'LAKEFILE'
        name = "Lean_RV64D"
        defaultTargets = ["LeanRV64D"]
        moreLeanArgs = ["--tstack=400000"]

        [[lean_lib]]
        name = "LeanRV64D"
        leanOptions.weak.linter.style.nameCheck = false
        moreLeancArgs= ["-fbracket-depth=500"]

        [[require]]
        name = "Sail"
        path = "../sail"
        LAKEFILE
            cd "$ws/model"
            lake build
            runHook postBuild
          '';
          installPhase = ''
            runHook preInstall
            # One olean tree, with the dependency merged in: `lean4export`
            # resolves `LeanRV64D`'s imports from the search path, and the
            # `Sail.*` oleans are built under the dependency's own `.lake`, not
            # under the model's (an install that missed them fails with
            # "unknown module prefix 'Sail'" — measured).
            mkdir -p $out/lib/lean
            cp -r .lake/build/lib/lean/* $out/lib/lean/
            cp -r "$NIX_BUILD_TOP/ws/sail/.lake/build/lib/lean/"* $out/lib/lean/
            runHook postInstall
          '';
        };

        # A Rust toolchain and a C compiler are here so the gate's two Rust-built
        # checks (`scripts/toy-witness`, `scripts/logos2mm0`) can link. Without
        # them `rustc`/`cargo` resolve to the host's rustup shims, whose `cc` is
        # the `nix-support/ld-wrapper.sh` of a rustup store path that has since
        # been garbage-collected: `collect2: error: ld returned 127`, which the
        # gate correctly reports as a gap but which is a property of this shell,
        # not of the checks.
        devShells.lean = pkgs.mkShell {
          packages = [
            lean
            self.packages.${system}.lean4export
            self.packages.${system}.mm0
            pkgs.python3
            pkgs.rustc
            pkgs.cargo
            pkgs.stdenv.cc
          ];
          RISCV_MODEL =
            "${self.packages.${system}.riscv-lean}/share/riscv-lean";
          # Both stems are then available without the script's `nix build`
          # fallback. This makes entering the shell depend on the 28-minute
          # Sail model build the first time (store-cached afterwards); the
          # script still falls back on its own if the variable is cleared, so a
          # lean shell without this line would only report `deref`/`store` as
          # NOT COVERED rather than lying about them.
          RISCV_MEMORY_MODEL =
            "${self.packages.${system}.sail-riscv-lean}/lib/lean";
        };

        # Shell for iterating on the from-mm build: nix develop .#mm0hs
        devShells.mm0hs = pkgs.mkShell {
          packages = [ ghcEnv pkgs.alex pkgs.happy ];
        };

        # The E5 comparator shell: GHC 9.10.3 and sweet-egison 0.1.2.1 next to
        # the harness, so `scripts/egison-compare` can be run without a host
        # GHC. Separate from `.ocaml`/`default` for the same reason as `.lean`:
        # the OCaml build must not depend on a Haskell store closure.
        devShells.egison = pkgs.mkShell {
          packages = [
            egisonGhc
            self.packages.${system}.egison-comparator
            pkgs.python3
          ];
          EGISON_COMPARATOR =
            "${self.packages.${system}.egison-comparator}/bin/egison-comparator";
        };
      });
}