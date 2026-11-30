#!/bin/sh
# Stage 2: musl, built by stage 1's tcc where tcc can and by the host compiler
# for what it cannot (SSE .s files, _Complex, varargs units, rejected units).
# The split is printed and stored, so "built by tcc" is never claimed for work
# tcc did not do.
set -eu

# tcc does not parse C99 `char buf[static N]` parameters.
sed -i 's/char __buf\[static 15+3\*sizeof(int)\]/char __buf[15+3*sizeof(int)]/' \
    musl-1.2.5/src/internal/syscall.h

# tcc has no `__builtin_va_list`; its x86_64 ABI is the SysV va_list struct.
cat >tcc-va.h <<'EOF'
#ifndef _AVM_TCC_VA_H
#define _AVM_TCC_VA_H
typedef struct {
    unsigned int gp_offset;
    unsigned int fp_offset;
    union {
        unsigned int overflow_offset;
        char *overflow_arg_area;
    };
    char *reg_save_area;
} __va_list_struct;
typedef __va_list_struct va_list[1];
#define __DEFINED_va_list 1
#define __DEFINED___isoc_va_list 1
#endif
EOF

# The policy wrapper. It counts *objects*: a link or a configure probe has no
# `-c` and is not a compile the split is about. `.s/.S` is tcc-first (it
# assembles almost all of musl's x86_64 assembly; the SSE/`.intel_syntax`
# files it cannot are retried with the host assembler), `_Complex` and the
# varargs units stay with the host cc (tcc has neither), and any other C file
# is tried with tcc and retried with the host cc when tcc rejects it.
cat >tcc-musl-cc <<'EOF'
#!/bin/sh
compile=0
src=""
asm=""
for a in "$@"; do
    case "$a" in
        -c) compile=1;;
        *.s|*.S) asm=$a;;
        *.c) src=$a;;
    esac
done
record() {
    [ "$compile" -eq 1 ] && echo "$1" >>"$AVM_COUNT/used-$1"
    return 0
}
if [ -n "$asm" ]; then
    if "$AVM_TCC" "$@" 2>"$AVM_COUNT/tcc-last-error"; then
        record tcc
        exit 0
    fi
    record host-asm
    exec "${AVM_HOSTCC:-cc}" "$@"
fi
case "$src" in
    */src/complex/*|src/complex/*) record host-complex; exec "${AVM_HOSTCC:-cc}" "$@";;
esac
if [ -n "$src" ] && grep -qE 'va_(start|arg|copy|end)[^a-zA-Z_]' "$src"; then
    record host-va
    exec "${AVM_HOSTCC:-cc}" "$@"
fi
if "$AVM_TCC" -include "$AVM_VA_H" "$@" 2>"$AVM_COUNT/tcc-last-error"; then
    record tcc
    exit 0
fi
record host-rejected
exec "${AVM_HOSTCC:-cc}" "$@"
EOF
chmod +x tcc-musl-cc

rm -rf tcc-count
mkdir -p tcc-count
export AVM_TCC="$AVM_BOOTSTRAP_SEED_OUT/bin/tcc"
export AVM_VA_H="$PWD/tcc-va.h"
export AVM_COUNT="$PWD/tcc-count"
export AVM_HOSTCC="${AVM_HOSTCC:-cc}"

cd musl-1.2.5
# musl's target detection runs `$CC -nostdlib -shared`, which tcc crashes on.
CC="$PWD/../tcc-musl-cc" ./configure \
    --target="$(uname -m)" --prefix="$out" --disable-shared
# configure empties AR when CC is a wrapper it cannot classify.
make -j"${JOBS:-4}" AR=ar RANLIB=ranlib
make install AR=ar RANLIB=ranlib
# The policy wrapper only builds musl; it lives in this stage's tree and is
# gone by stage 3. The installed musl-gcc must default to the declared host
# compiler (`gcc` on the toolchain PATH), and its specs already name this
# output directory, which the chain binds for its dependents.
rm -f obj/musl-gcc
make install-tools ALL_TOOLS=obj/musl-gcc WRAPCC_GCC=gcc
make install-libs TOOL_LIBS=lib/musl-gcc.specs AR=ar RANLIB=ranlib

count() { wc -l <"$AVM_COUNT/used-$1" 2>/dev/null || echo 0; }
tcc_objects=$(count tcc)
host_asm=$(count host-asm)
host_complex=$(count host-complex)
host_va=$(count host-va)
host_rejected=$(count host-rejected)
host_objects=$((host_asm + host_complex + host_va + host_rejected))
printf 'split: %s objects by tcc, %s by host cc (asm %s, complex %s, varargs %s, rejected %s)\n' \
    "$tcc_objects" "$host_objects" "$host_asm" "$host_complex" "$host_va" "$host_rejected"

# A static link may ask for the host compiler's `libatomic_asneeded` stub;
# its directory is passed when the declared host compiler has one.
link="-static"
[ -n "${AVM_HOSTCC_LIB:-}" ] && link="$link -L$AVM_HOSTCC_LIB"
printf 'int main(void){return 9;}\n' >"$out/smoke.c"
"$out/bin/musl-gcc" $link -o "$out/smoke" "$out/smoke.c"
"$out/smoke" || [ "$?" -eq 9 ]
rm -f "$out/smoke" "$out/smoke.c"
echo "stage 2: musl-gcc links and runs a static program"
