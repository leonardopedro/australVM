#!/bin/sh
# Stage 2: musl, built by stage 1's tcc where tcc can and by the host compiler
# for what it cannot (SSE .s files, rejected units).
# The split is printed and stored, so "built by tcc" is never claimed for work
# tcc did not do.
set -eu

# tcc does not parse C99 `T buf[static N]` parameters, which musl uses as an
# optimisation hint in syscall.h and the resolver's lookup.h. Dropping the
# `static` keyword leaves the parameter type and its meaning unchanged.
find musl-1.2.5/src musl-1.2.5/include musl-1.2.5/arch \
    \( -name '*.c' -o -name '*.h' \) -print | while read -r f; do
    if grep -q '\[static ' "$f"; then sed -i 's/\[static /[/g' "$f"; fi
done

# musl's x86_64 math overrides reach for asm operand classes tcc's codegen does
# not have: x87 stack registers (`t`), SSE registers (`x`) and `st` clobbers.
# Every one of those units has a portable C implementation in src/math, and
# musl's Makefile drops the generic object only while the override exists
# (REPLACED_OBJS), so removing the override makes the same symbol come from the
# generic source and lets tcc compile it.
for f in fabs fabsf fabsl fmodl llrint llrintf llrintl lrint lrintf lrintl \
         remainderl rintl sqrt sqrtf sqrtl remquol; do
    if [ ! -f "musl-1.2.5/src/math/$f.c" ]; then
        echo "stage 2: no generic src/math/$f.c for the removed $f override" >&2
        exit 1
    fi
    rm -f "musl-1.2.5/src/math/$(uname -m)/$f.c"
done

# tcc 0.9.27 has no C99 `_Complex`, and musl's src/complex *is* the generic
# implementation (there is no src/complex/$(uname -m) override to delete), so
# the 68 units cannot be routed to anything tcc can compile: measured
# 2026-11-30, 0 of 68 compile. Upstream's remedy is to remove them
# (live-bootstrap does; musl's FAQ names the same), so complex math leaves the
# libc and the units are not host-compiled either. `include/complex.h` stays,
# so a program that only includes it still builds, and one that calls a
# complex function fails at link rather than being quietly wrong.
complex_dir="musl-1.2.5/src/complex"
if [ ! -d "$complex_dir" ]; then
    echo "stage 2: no $complex_dir to remove" >&2
    exit 1
fi
# No C unit outside src/complex may call one of these: such a unit would fail
# to link below, and naming it here says which file, before anything is built.
for f in "$complex_dir"/*.c; do
    name=${f##*/}
    name=${name%.c}
    case "$name" in __*) continue;; esac
    users=$(grep -rlw --include='*.c' -- "$name" musl-1.2.5/src \
                musl-1.2.5/include musl-1.2.5/arch 2>/dev/null |
            grep -v "^$complex_dir/" || true)
    if [ -n "$users" ]; then
        echo "stage 2: $name is called outside $complex_dir: $users" >&2
        exit 1
    fi
done
# The unit names travel with the stage, so `complex-census` can check the
# installed archive afterwards without the directory.
complex_units="$PWD/complex-units.txt"
: >"$complex_units"
for f in "$complex_dir"/*.c; do
    name=${f##*/}
    printf '%s\n' "${name%.c}" >>"$complex_units"
done
rm -rf "$complex_dir"

# tcc has no `__builtin_va_list`; its x86_64 ABI is the SysV va_list struct,
# and musl's `stdarg.h` spells the operations as `__builtin_va_*`, which tcc
# 0.9.27 implements only for arm64. `tcc-va.h` (a committed file, so this
# script and the probe share one shim) names the type for both spellings
# musl's headers declare with and maps the operations onto tcc's own
# `__va_start`/`__va_arg` layout as `static inline` functions, so no object
# needs libtcc1.a at link time. scripts/pkg-stages/va-abi-test checks that
# layout against the linker's compiler in both directions.
if [ -z "${AVM_STAGE_DIR:-}" ]; then
    echo "stage 2: AVM_STAGE_DIR is unset; cannot find the stage support files" >&2
    exit 1
fi
cp "$AVM_STAGE_DIR/tcc-va.h" tcc-va.h

# tcc pins a `register ... __asm__("r10")` variable only when the name is
# spelled `%r10`; musl's 5- and 6-argument syscall wrappers rely on the pin
# (without it the 6th `"r"` operand exhausts tcc's asm registers). The macro
# keeps the host compiler's spelling, which GCC requires without the `%`.
syscall_arch="musl-1.2.5/arch/$(uname -m)/syscall_arch.h"
if [ -f "$syscall_arch" ]; then
    sed -i '1i #ifdef __TINYC__\n#define __AVM_ASM_REG(r) "%" r\n#else\n#define __AVM_ASM_REG(r) r\n#endif' \
        "$syscall_arch"
    sed -i -e 's/__asm__("r10")/__asm__(__AVM_ASM_REG("r10"))/' \
           -e 's/__asm__("r8")/__asm__(__AVM_ASM_REG("r8"))/' \
           -e 's/__asm__("r9")/__asm__(__AVM_ASM_REG("r9"))/' "$syscall_arch"
fi

# The policy wrapper. It counts *objects*: a link or a configure probe has no
# `-c` and is not a compile the split is about. `.s/.S` is tcc-first (it
# assembles almost all of musl's x86_64 assembly; the SSE/`.intel_syntax`
# files it cannot are retried with the host assembler), and any other C file
# is tried with tcc and retried with the host cc when tcc rejects it.
cat >tcc-musl-cc <<'EOF'
#!/bin/sh
compile=0
src=""
asm=""
out=""
prev=""
for a in "$@"; do
    case "$a" in
        -c) compile=1;;
        *.s|*.S) asm=$a;;
        *.c) src=$a;;
    esac
    [ "$prev" = "-o" ] && out=$a
    prev=$a
done
# Only musl's own objects count: make writes them under `obj/`, while a
# configure probe is `-c` too but produces a throwaway file and is not a unit
# of the library the split is about.
case "$out" in
    obj/*) ;;
    *) compile=0 ;;
esac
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
if "$AVM_TCC" -include "$AVM_VA_H" "$@" 2>"$AVM_COUNT/tcc-last-error"; then
    record tcc
    exit 0
fi
# Record *why* tcc rejected the unit, so the host bucket is a measured
# classification and the next widening starts from the classes, not a guess.
# Only a counted object is classified: configure and link probes are not the
# split's units, and counting their failures would make the classes outnumber
# the `rejected` figure they explain.
if [ "$compile" -eq 1 ]; then
    err=$(sed -nE 's/^[^:]*:[0-9]+: error: //p' "$AVM_COUNT/tcc-last-error" | tail -1)
    printf '%s|%s\n' "${src:-?}" "${err:-<no error line>}" >>"$AVM_COUNT/rejected.log"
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

# Measure the narrowing instead of describing it: no removed unit and no
# `include/complex.h` function may be defined by what this stage installed,
# and the list is written into the output tree (`share/avm/narrowing.txt`), so
# the store cell itself records what the libc does not have.
complex_line=$("$AVM_STAGE_DIR/complex-census" "$out" "$complex_units")
echo "stage 2: $complex_line"

count() { wc -l <"$AVM_COUNT/used-$1" 2>/dev/null || echo 0; }
tcc_objects=$(count tcc)
host_asm=$(count host-asm)
host_va=$(count host-va)
host_rejected=$(count host-rejected)
host_objects=$((host_asm + host_va + host_rejected))
printf 'split: %s objects by tcc, %s by host cc (asm %s, varargs %s, rejected %s)\n' \
    "$tcc_objects" "$host_objects" "$host_asm" "$host_va" "$host_rejected"
if [ -s "$AVM_COUNT/rejected.log" ]; then
    echo 'rejected classes (tcc error, object count):'
    cut -d'|' -f2- "$AVM_COUNT/rejected.log" | sort | uniq -c | sort -rn |
        sed 's/^ *\([0-9]*\) /  \1 /'
fi

# A static link may ask for the host compiler's `libatomic_asneeded` stub;
# its directory is passed when the declared host compiler has one.
link="-static"
[ -n "${AVM_HOSTCC_LIB:-}" ] && link="$link -L$AVM_HOSTCC_LIB"
printf 'int main(void){return 9;}\n' >"$out/smoke.c"
"$out/bin/musl-gcc" $link -o "$out/smoke" "$out/smoke.c"
"$out/smoke" || [ "$?" -eq 9 ]
rm -f "$out/smoke" "$out/smoke.c"
echo "stage 2: musl-gcc links and runs a static program"

# The math overrides removed above are portable C compiled by tcc now, so
# their values are tcc's responsibility and are checked through the stage's
# own musl-gcc, not the host compiler.
"$AVM_STAGE_DIR/libm-conformance" "$out/bin/musl-gcc" ${AVM_HOSTCC_LIB:+-L$AVM_HOSTCC_LIB}
echo "stage 2: the generic libm functions conform"

# The variadic units are tcc objects too, so their `va_list` is checked
# against a caller built by the compiler that links this libc (both
# directions, mixed register and stack arguments).
"$AVM_STAGE_DIR/va-abi-test" "$AVM_TCC" "$out/bin/musl-gcc" ${AVM_HOSTCC_LIB:+-L$AVM_HOSTCC_LIB}
echo "stage 2: the tcc va_list matches the SysV caller ABI"
