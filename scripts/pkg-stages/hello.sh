#!/bin/sh
# Stage 4: GNU hello, built statically against stage 2's musl. This stage's
# source archive is unpacked by stage 3's busybox tar and its script (and every
# `#!/bin/sh` configure/make spawns) runs on stage 3's busybox sh.
set -eu

MUSL_GCC="$AVM_MUSL_OUT/bin/musl-gcc"
cd hello-2.12
# -static: the link must use stage-2 musl, not the host's glibc.
# The canonical archive gives every file the same (zero) mtime, and
# configure then writes config.status/Makefile "now". A uniform old time on
# the shipped tree keeps autotools from treating configure.ac/m4 inputs as
# newer and rebuilding with aclocal/autoheader, which are not in the
# toolchain and not needed by a release tarball.
find . -exec touch -t 200001010000 {} +
LDFLAGS="-static${AVM_HOSTCC_LIB:+ -L$AVM_HOSTCC_LIB}"
CC="$MUSL_GCC" LDFLAGS="$LDFLAGS" ./configure --prefix="$out"
# The shipped gnulib headers are now older than config.status, which would
# re-run their sed/gperf rules; they are the generated release files already.
find . -name '*.h' -exec touch {} +
make -j"${JOBS:-4}"
make install
"$out/bin/hello" >"$out/greeting"
grep -q 'Hello, world!' "$out/greeting"
echo "stage 4: hello built with stage-2 musl and runs: $(head -1 "$out/greeting")"
rm -f "$out/greeting"
