#!/bin/sh
# Stage 3: busybox, built statically against stage 2's musl. Its `sh` and
# `tar` applets become stage 4's shell and unpacker.
set -eu

KERNEL_HEADERS=${KERNEL_HEADERS:-}
if [ -z "$KERNEL_HEADERS" ]; then
    for d in /nix/store/*-linux-headers-*/include; do
        if [ -d "$d/linux" ]; then
            KERNEL_HEADERS=$d
            break
        fi
    done
fi
if [ -z "$KERNEL_HEADERS" ] || [ ! -d "$KERNEL_HEADERS/linux" ]; then
    echo "stage 3: no kernel UAPI headers (set KERNEL_HEADERS)" >&2
    exit 1
fi

MUSL_GCC="$AVM_MUSL_OUT/bin/musl-gcc"
cd busybox-1.36.1
# kconfig writes the wall clock into `include/autoconf.h` and the banner prints
# it, so the same inputs would get a different address on every run. Its own
# `KCONFIG_NOTIMESTAMP` leaves the timestamp out, which makes two builds of
# this stage byte-identical (the other three stages already are).
export KCONFIG_NOTIMESTAMP=1
make defconfig
# busybox 1.36.1's tc.c needs the CBQ UAPI, removed from these kernel headers.
sed -i 's/^CONFIG_TC=y/# CONFIG_TC is not set/' .config
# musl-gcc's specs are -nostdlib, so -lc is not implicit; without -static ld
# would take the host's glibc instead of stage 2's musl.
LDFLAGS="-static${AVM_HOSTCC_LIB:+ -L$AVM_HOSTCC_LIB}"
make -j"${JOBS:-4}" CC="$MUSL_GCC -I$KERNEL_HEADERS" LDFLAGS="$LDFLAGS" LDLIBS=-lc
mkdir -p "$out/bin"
cp busybox "$out/bin/busybox"
ln -sf busybox "$out/bin/sh"
ln -sf busybox "$out/bin/tar"
"$out/bin/busybox" echo "stage 3: busybox built with stage-2 musl (kernel headers: $KERNEL_HEADERS)"
