#!/bin/sh
# Stage 1: tcc, built by the declared host compiler against the bootstrap
# sysroot. The static-PLT patch is the measured fix for a tcc-linked static
# program jumping through a zero GOT entry (see tcc-static-plt.patch).
set -eu

patch -p1 -d tcc-0.9.27 <"$AVM_STAGE_DIR/tcc-static-plt.patch"
cd tcc-0.9.27
./configure \
    --cc="${AVM_HOSTCC:-cc}" \
    --config-musl \
    --prefix="$out" \
    --sysincludepaths="$AVM_SYSROOT/include" \
    --libpaths="$AVM_SYSROOT/lib" \
    --crtprefix="$AVM_SYSROOT/lib"
make -j"${JOBS:-4}"
make install

# The stage is only `ok` if the tool it installed links and runs.
printf 'int main(void){return 0;}\n' >"$out/probe.c"
"$out/bin/tcc" -static -o "$out/probe" "$out/probe.c"
"$out/probe"
rm -f "$out/probe" "$out/probe.c"

echo "stage 1: tcc $("$out/bin/tcc" -v 2>&1 | head -1)"
