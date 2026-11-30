/* The callee and the caller of one variadic call, compiled separately.
 *
 * `scripts/pkg-stages/va-abi-test` compiles this file twice: without
 * AVM_VA_TEST_MAIN it is the variadic callee (which reads its arguments
 * through the shim), and with it, the caller that supplies them. Building each
 * side with a different compiler is the point: the argument list mixes an int,
 * a double, a `long long`, a pointer, a `long double` and eight more ints, so
 * arguments land in both the general-purpose and SSE register save areas and
 * then on the stack, and `va_copy` must see the same first argument.
 *
 * The tcc side is compiled with `-include tcc-va.h` (no `_Complex`, no
 * `<stdarg.h>` from musl); the gcc side uses the real `<stdarg.h>`. If the two
 * disagree about the SysV layout the returned sum differs and `main` returns 1.
 */
#ifndef AVM_VA_TEST_MAIN

#include <stdarg.h>

long long avm_va_probe(int n, ...)
{
    va_list ap, cp;
    long long acc = 0;
    const char *s;
    int i;

    va_start(ap, n);
    va_copy(cp, ap);
    acc += va_arg(cp, int); /* the first argument, read through the copy */
    va_end(cp);

    acc += va_arg(ap, int);                            /* GP register */
    acc += (long long)(va_arg(ap, double) * 1000);     /* SSE register */
    acc += va_arg(ap, long long);                      /* GP register */
    s = va_arg(ap, const char *);                      /* GP register */
    acc += s[0];
    acc += (long long)(va_arg(ap, long double) * 100); /* stack */
    for (i = 0; i < n; i++)
        acc += va_arg(ap, int);                        /* register, then stack */
    va_end(ap);
    return acc;
}

#else /* AVM_VA_TEST_MAIN */

extern int printf(const char *, ...);

long long avm_va_probe(int n, ...);

int main(void)
{
    const long long want = 1000002812LL;
    long long got = avm_va_probe(8, 7, 2.5, 1000000000LL, "A", 1.25L,
                                 10, 11, 12, 13, 14, 15, 16, 17);

    if (got != want) {
        printf("va_list ABI: got %lld, want %lld\n", got, want);
        return 1;
    }
    return 0;
}

#endif
