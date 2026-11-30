/* The x86_64 `va_list` tcc can compile.
 *
 * tcc has no `__builtin_va_list`; its x86_64 ABI is the SysV va_list struct.
 * `--config-musl` (stage 1) makes tcc predefine `__DEFINED_va_list`,
 * `__DEFINED___isoc_va_list` and `__isoc_va_list` (`void *`), so musl's own
 * typedefs are skipped; undo those and name one type for both spellings its
 * headers declare with, or stdio's `v*printf` declarations and definitions
 * disagree.
 *
 * musl's `stdarg.h` expresses the operations as `__builtin_va_*`, which tcc
 * 0.9.27 implements only for arm64; its x86_64 backend instead has real
 * `__va_start`/`__va_arg` helpers in libtcc1.a, driven by
 * `__builtin_frame_address(0)`. Suppressing musl's header (`_STDARG_H`) and
 * mapping the operations onto the same helpers as `static inline` functions
 * keeps the calls inside each object, so a musl libc linked later by the host
 * compiler does not need tcc's libtcc1.a. The layout is tcc's own, which is the
 * SysV x86_64 va_list gcc's callers pass; scripts/pkg-stages/va-abi-test
 * checks that with a mixed register/stack argument list in both directions.
 */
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
