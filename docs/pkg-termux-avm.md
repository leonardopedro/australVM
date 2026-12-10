# `pkg termux translation`: the tier-0 job, step by step

What each step of `.github/workflows/pkg-termux-avm.yml` is supposed to prove,
in the order GitHub runs it, and the message it fails with. Triage reads down
this list: the first `Failure signature` that matches is the finding, and the
steps after it were never reached.

Two facts about the job's shape, because they explain most "nothing ran" reads:

- Only `workflow_dispatch` runs `build-tier0-aarch64`. `push`, `pull_request`
  and the Monday `schedule` run `translate` alone, so a green push says nothing
  about the container job. Dispatch with
  `GH_TOKEN=<pat> make dispatch-pkg-termux-avm` (see the Makefile target for the
  token's required scopes).
- A dispatched run is read with `make triage-pkg-termux-avm` (`RUN=<id>` for an
  older one). It needs no token: the job list, each job's steps and a red
  step's annotations are readable, while `…/jobs/<id>/logs` answers 403
  without admin rights. A step publishes at most ten annotations, so a job
  showing ten may have dropped more — the census in `avm-pkg` is written for
  that cap, and for the tier-0 jobs the ten are the failure signatures below.
  Exit 0 is "every job green or skipped", 1 is red or unfinished, and 2 means
  nothing could be judged (an unreadable answer), which is never a green run.
  The reader's printed shapes are pinned offline by
  `scripts/pkg-termux-avm-triage-selftest` (fixtures via `--fixtures DIR`, no
  token, no network), which `scripts/verify-invariants` runs.
- The two build jobs run in different runners: tier 0 inside the pinned
  `ghcr.io/termux/package-builder` image, the audit on a plain `ubuntu-latest`
  that only sees the uploaded `.deb`s. A failure in the second cannot be caused
  by the image.
- The cross-configure step and the dispatch target's status branches are pinned
  by `scripts/pkg-termux-avm-selftest`, which `scripts/verify-invariants` runs.
  It reads this workflow's step and drives the target against a stub `curl`, so
  it needs neither a token nor a run — and a change to the wording below is a
  change to that selftest too.

## `translate` (every event)

| # | step | proves |
|---|------|--------|
| 1 | checkout australVM | — |
| 2 | install rust | the translator and `avm-pkg` have a toolchain |
| 3 | cache avm-pkg build | — (a cache miss is slower, not red) |
| 4 | checkout the pinned termux-packages tree | `TERMUX_PACKAGES_REV` exists upstream |
| 5 | build the translator and avm-pkg | `avm-termux` + `avm-cli` compile in release |
| 6 | translate every committed tier | no recipe in any tier is refused, and no tier member is missing from the pinned tree |
| 7 | resolve each tier plan | every dependency edge stays inside its tier (`avm-pkg eval`) |
| 8 | publish the translated bundle to R2 | skipped without `R2_BUCKET`/secrets |
| 9 | upload the translation evidence | `always()`, so it runs even when 6–8 failed |

Failure signatures:

- `tier <n>: members missing from the pinned tree: [...]` — the pin moved under
  the tier manifest, or a package moved between `packages/` and `x11-packages/`.
  Fix the manifest or the pin; do not drop the member.
- `termux2avm` exiting non-zero with a recipe named — the translator refused
  that recipe. That is the intended red: a refusal is reported by recipe, not
  by a later stage.
- `avm-pkg eval` refusal naming an edge — a tier's closure is incomplete.

## `build-tier0-aarch64` (dispatch only)

| # | step | proves |
|---|------|--------|
| 1 | checkout australVM | — |
| 2 | checkout the pinned termux-packages tree | same pin as `translate` |
| 3 | provision the cross toolchain | the image is amd64, has `fuse-overlayfs`, and has NDK r30 at `properties.sh`'s path |
| 4 | build every tier-0 member | `build-package.sh -a aarch64` builds all fifteen members |
| 5 | the configure was a cross configure | at least one package ran `configure`, and every log (except `host-build`) is an aarch64 Android configure through the NDK clang |
| 6 | upload the aarch64 packages | `termux-packages/output/*.deb` exists |

### 3. provision the cross toolchain

Succeeds with:

```
fuse-overlayfs version ...
NDK 30 at /home/.../lib/android-ndk-r30
```

Signatures:

- `the toolchain image is amd64; this runner is <arch>` — the pinned image
  digest is the amd64 manifest; a runner that cannot run it is an
  infrastructure change, not a repo bug.
- `fuse-overlayfs is missing; installing it` followed by an `apt-get` failure —
  the image runs without root and without passwordless `sudo -n`. The overlay is
  what Termux's standalone toolchain needs; a missing `fuse-overlayfs` surface
  later as `termux_setup_toolchain_30.sh: line 137: fuse-overlayfs: command not
  found` inside step 4, so a failure here is the honest report.
- `NDK 30 is not at <path>; installing it` followed by download errors — the
  `setup-android-sdk.sh` fetch, not the build. The step then re-greps
  `source.properties`, so a partial install fails here rather than mid-configure.
- `grep: .../source.properties: No such file or directory` — the NDK landed
  somewhere else. `properties.sh` is the single source of the path; check that
  the step sourced it from the `termux-packages` checkout and not from `$HOME`.

### 4. build every tier-0 member

Termux prints `termux - building <pkg> for arch aarch64...` before each member,
so the last such line before the error names the package that failed. Expected
signatures, all of them Termux's own:

- `termux_error_exit: <checkpoint>` — a recipe's checkpoint refused; the message
  names the condition, and the package is the last `building` line.
- `configure: error: <reason>` — the package's configure ran (good: the
  toolchain works) and rejected something; read the preceding lines for the
  `--host`/CC it was given.
- `error: ... not found` for a build dependency — a member is missing from the
  tier manifest, which is a manifest fix, not a recipe patch.

### 5. the configure was a cross configure

Where a log lives is Termux's variable, not a fixed path: `TERMUX_TOPDIR`
defaults to `$HOME/.termux-build`, `TERMUX_PKG_BUILDDIR` is
`$TERMUX_TOPDIR/<pkg>/build`, and recipes move it to `<pkg>/src` when
`TERMUX_PKG_BUILD_IN_SRC=true` or to `<pkg>/multilib-build` for a 32-bit pass.
The step therefore searches each package's topdir for `config.log`, skipping
`host-build` (tools for the build machine, whose configure is a *host*
configure), `cache`, `subpackages`, and the `_`/`.`-prefixed farm state. It
honours `TERMUX_TOPDIR` when the step environment sets it.

Succeeds with `cross configure: N config.log(s) under <top>`.

Signatures:

- `no build directory at <top>; build-package.sh never ran` — step 4 never
  started, or `TERMUX_TOPDIR` points at a directory the build did not use.
- `no package ran configure under <top>; the tier never exercised the cross
  toolchain` — every member configured somewhere this step does not look (then
  fix the search, the log location is Termux's), or the tier genuinely built
  without running a single `configure`.
- `<log> did not configure for aarch64-linux-android` — a package configured for
  the build machine. `host-build` is already excluded, so this is a real
  host-configure in the cross build.
- `<log> did not use the NDK clang` — `--host` is right but the compiler is not
  the NDK's; usually a recipe overriding `CC`.

### 6. upload the aarch64 packages

- `no files were found with the provided path: termux-packages/output/*.deb` —
  step 4 wrote nothing to `output/`, so it failed even if the step before it
  passed. `if-no-files-found: error` is deliberate: an empty artifact must not
  read as a successful build.

## `audit-tier0-aarch64` (after a successful build)

| # | step | proves |
|---|------|--------|
| 1–3 | checkout, install rust, build avm-pkg | — |
| 4 | download the aarch64 packages | the build's artifact was non-empty |
| 5 | extract the payloads and audit every produced ELF | every ELF in the `.deb` data trees matches `android-aarch64` |
| 6 | publish the aarch64 packages to R2 | skipped without `vars.R2_BUCKET` |
| 7 | upload the audit evidence | `always()` |

The extraction and the audit are `scripts/pkg-tier0-audit`, whose `selftest`
requires a host ELF to be refused, so this job and the `verify-invariants` gate
exercise the same code. Both modes locate `dpkg-deb` the same way — `PATH`, a
nix store copy, then `nix build nixpkgs#dpkg` — and the selftest drives all
three arms plus the refusal, so neither the gate nor the job depends on a
caller having put the package on `PATH`. The script also builds `avm-pkg`
itself (debug, `-j 2`) when the checkout has no binary or one that predates the
`audit` subcommand, so a stale build is repaired instead of being reported as
an absent tool; the gate has a second row that runs the selftest with
`AVM_PKG_TARGET_DIR` pointing at an empty directory, which is the only way to
measure that repair when an earlier row has already left a binary behind.

Signatures:

- `scripts/pkg-tier0-audit` exit 2 — its tooling is absent, or the tree could not
  produce `avm-pkg`: `dpkg-deb` not locatable, no `cargo`, the build failed, or
  the rebuilt binary's `help` still lacks `audit`. It is a gap, not a finding
  about the packages.
- exit 1 with an ELF named — that binary's `e_machine`/ABI is not aarch64
  Android. Check whether the file came from the host build (`host-build` tools
  must not be packaged) or from a recipe that bypassed `CC`.
- `read <payload>/…/copyright: No such file or directory (os error 2)` — a
  *dangling* symlink aborted the walk. Measured 2026-12-09: Termux ships
  `share/doc/<pkg>/copyright -> ../../LICENSES/<id>.txt` and the `LICENSES`
  tree is not in the package, so a payload has thirty of them in a three-package
  subset. Fixed in `collect_files`: a link that names nothing is skipped, since
  it cannot be an ELF.
- `ELF text names the upstream prefix `/data/data/com.termux/files/usr/lib`,
  which this application id cannot reach` — gate G1's contamination rule, and
  **it refuses every stock Termux package**: 154 ELFs in the 90 `.deb`s of a
  `bash dash grep` build carry that prefix, `attr`'s `DT_RUNPATH` being exactly
  it. This is not a wrong-ABI finding; it is the rule saying a payload built for
  Termux's own prefix cannot be installed under another application id. The step
  cannot go green until the payload is relocated to `$ORIGIN`-relative paths:
  `judge` calls `scan_contamination` before any profile rule
  (`safestos/pkg/avm-exec/src/elf_audit.rs`) and the refusal is pinned under
  `posix-generic` as well as the Android profiles, so "audit it against a
  profile whose prefix is Termux's" is not a choice the profiles offer — it
  would be a change to gate G1 itself. Either way the decision is about what the
  installer promises, not about this job.

## What a local proxy run measured (2026-12-09)

No dispatch could be made (no token in the environment), so the three steps were
run directly in the pinned image with `podman`, over the pinned
`termux-packages` tree. It measures the steps, not the runner:

- **3 passed**, both branches: `fuse-overlayfs version 1.13` straight from the
  image, and `NDK 30 at /root/lib/android-ndk-r30` after `setup-android-sdk.sh`
  ran (the image has no NDK under `$HOME`).
- **5 passed against a real tree**: after building `bash dash grep` (and their
  dependency closure), the step printed `cross configure: 32 config.log(s) under
  /root/.termux-build` and exited 0. The logs sit at
  `<topdir>/<pkg>/build/config.log` and carry `--host=aarch64-linux-android` and
  `…/aarch64-linux-android24-clang`, so the two greps match real output rather
  than only the stub trees of `scripts/pkg-termux-avm-selftest`.
- **4 cannot complete under rootless `podman`**: the `less` tarball carries
  uid/gid 197609 (its release was built on Windows) and a user namespace cannot
  `chown` to it, so `tar` exits inside `termux_step_get_source`. As root those
  chowns succeed, so this is the local environment and not the job; the proxy
  run sets `TAR_OPTIONS="--no-same-owner --no-same-permissions"` to continue.
  `fuse-overlayfs` needs `--device /dev/fuse --cap-add SYS_ADMIN` here, for the
  same reason: the overlay mount is what `termux_setup_toolchain_30.sh` does.
- **6 was reached** and failed twice, in the two ways listed above: the dangling
  `copyright` link (now fixed) and then the Termux-prefix refusal. So the tier-0
  job's first real run will be red at step 6 for the prefix reason, whatever
  step 4 does.
