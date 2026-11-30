#!/bin/sh
# Stage 2: musl, built by stage 1's tcc where tcc can and by the host compiler
# for what it cannot (SSE .s files, _Complex, rejected units).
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

# tcc has no `__builtin_va_list`; its x86_64 ABI is the SysV va_list struct.
# `--config-musl` (stage 1) makes tcc predefine `__DEFINED_va_list`,
# `__DEFINED___isoc_va_list` and `__isoc_va_list` (`void *`), so musl's own
# typedefs are skipped; undo those and name one type for both spellings its
# headers declare with, or stdio's `v*printf` declarations and definitions
# disagree.
#
# musl's `stdarg.h` expresses the operations as `__builtin_va_*`, which tcc
# 0.9.27 implements only for arm64; its x86_64 backend instead has real
# `__va_start`/`__va_arg` helpers in libtcc1.a, driven by
# `__builtin_frame_address(0)`. Suppressing musl's header (`_STDARG_H`) and
# mapping the operations onto the same helpers as `static inline` functions
# keeps the calls inside each object, so a musl libc linked later by the host
# compiler does not need tcc's libtcc1.a. The layout is tcc's own, which is the
# SysV x86_64 va_list gcc's callers pass.
cat >tcc-va.h <<'EOF'
#ifndef _AVM_TCC_VA_H
#define _AVM_TCC_VA_H
#undef __DEFINED_va_list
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
#undef __isoc_va_list
#define __isoc_va_list __va_list_struct *
/* musl's stdarg.h would redefine these as builtins tcc does not have. */
#define _STDARG_H 1
enum __avm_va_arg_type { __avm_gen_reg, __avm_float_reg, __avm_stack };
static inline void __avm_va_start(__va_list_struct *ap, void *fp)
{
    *ap = *(__va_list_struct *)((char *)fp - 16);
    ap->overflow_arg_area = (char *)fp + ap->overflow_offset;
    ap->reg_save_area = (char *)fp - 176 - 16;
}
static inline void *__avm_va_arg(__va_list_struct *ap, int arg_type, int size,
                                 int align)
{
    size = (size + 7) & ~7;
    align = (align + 7) & ~7;
    switch (arg_type) {
    case __avm_gen_reg:
        if (ap->gp_offset + size <= 48) {
            ap->gp_offset += size;
            return ap->reg_save_area + ap->gp_offset - size;
        }
        goto use_overflow_area;
    case __avm_float_reg:
        if (ap->fp_offset < 128 + 48) {
            ap->fp_offset += 16;
            return ap->reg_save_area + ap->fp_offset - 16;
        }
        size = 8;
        goto use_overflow_area;
    case __avm_stack:
    use_overflow_area:
        ap->overflow_arg_area += size;
        ap->overflow_arg_area =
            (char *)((long long)(ap->overflow_arg_area + align - 1) & -align);
        return ap->overflow_arg_area - size;
    }
    return 0;
}
#define va_start(ap, last) __avm_va_start(ap, __builtin_frame_address(0))
#define va_arg(ap, type)                                                    \
    (*(type *)(__avm_va_arg((ap), __builtin_va_arg_types(type),             \
                            sizeof(type), __alignof__(type))))
#define va_copy(dest, src) (*(dest) = *(src))
#define va_end(ap)
#endif
EOF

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
# files it cannot are retried with the host assembler), `_Complex` stays with
# the host cc (tcc has no complex types), and any other C file is tried with
# tcc and retried with the host cc when tcc rejects it.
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
case "$src" in
    */src/complex/*|src/complex/*) record host-complex; exec "${AVM_HOSTCC:-cc}" "$@";;
esac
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

count() { wc -l <"$AVM_COUNT/used-$1" 2>/dev/null || echo 0; }
tcc_objects=$(count tcc)
host_asm=$(count host-asm)
host_complex=$(count host-complex)
host_va=$(count host-va)
host_rejected=$(count host-rejected)
host_objects=$((host_asm + host_complex + host_va + host_rejected))
printf 'split: %s objects by tcc, %s by host cc (asm %s, complex %s, varargs %s, rejected %s)\n' \
    "$tcc_objects" "$host_objects" "$host_asm" "$host_complex" "$host_va" "$host_rejected"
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
if [ -z "${AVM_STAGE_DIR:-}" ]; then
    echo "stage 2: AVM_STAGE_DIR is unset; cannot find libm-conformance" >&2
    exit 1
fi
"$AVM_STAGE_DIR/libm-conformance" "$out/bin/musl-gcc" ${AVM_HOSTCC_LIB:+-L$AVM_HOSTCC_LIB}
echo "stage 2: the generic libm functions conform"
