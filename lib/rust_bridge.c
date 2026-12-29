/*
 * rust_bridge.c
 * C stub for linking Rust library with OCaml
 */

#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <caml/mlvalues.h>
#include <caml/memory.h>
#include <caml/alloc.h>

/* Forward declaration from Rust bridge */
extern int64_t compile_to_function(const unsigned char* data, int len);
extern int64_t cranelift_init(void);
extern int64_t cranelift_is_ready(void);
extern int64_t execute_function(void* ptr);
extern int64_t execute_function_1(void* ptr, int64_t arg1);
extern int64_t execute_function_2(void* ptr, int64_t arg1, int64_t arg2);
extern const char* cranelift_last_error(void);
extern void cranelift_clear_error(void);
extern int64_t au_cedar_load_policy(const char* policy);
extern int64_t au_cedar_check_runtime(const char* p, const char* a, const char* r);
extern void au_set_cell_jit_ptr(void* desc, void* jit);
extern int au_cell_swap(uint64_t old_id, void* new_desc);
extern void scheduler_dispatch(void (*func)(void*), void* state);
extern void* lookup_function(const unsigned char* name, int len);
extern char* list_compiled_function_names(void);
extern void cranelift_free_string(char* s);
extern char* austral_unf_translate(const char* src);
extern char* austral_defeq_translate(const char* src_a, const char* src_b);
extern char* hardware_bounds_gate(const char* plan_json, const char* outdir);
extern char* hardware_default_machine_profile(void);
extern char* hardware_default_host_profile(void);
extern uint64_t austral_install_arena(int64_t size);
extern uint64_t austral_arena_used(void);
extern void* austral_runtime_alloc(int64_t size);
extern void austral_runtime_free(void* ptr);
extern void set_allow_all(void);
extern void set_link_time_imports(int on);
extern int64_t safestos_load_auth_manifest(const unsigned char* ptr, size_t len);
extern void* cranelift_swap_binary(const unsigned char* data, int len);

/* OCaml's scheduler_dispatch for linker symbol resolution */
void scheduler_dispatch(void (*func)(void*), void* state) {
    if (func) {
        func(state);
    }
}

/* Support function for OCaml FFI */
CAMLprim value ocaml_compile_to_function(value ir_data, value ir_len) {
    CAMLparam2(ir_data, ir_len);
    int64_t ptr = compile_to_function((const unsigned char*)String_val(ir_data), Int_val(ir_len));
    CAMLreturn(caml_copy_int64(ptr));
}

/* Initialize bridge */
CAMLprim value ocaml_initialize_bridge(value unit) {
    CAMLparam1(unit);
    int64_t res = cranelift_init();
    CAMLreturn(caml_copy_int64(res));
}

/* Check if ready */
CAMLprim value ocaml_bridge_ready(value unit) {
    CAMLparam1(unit);
    int64_t res = cranelift_is_ready();
    CAMLreturn(caml_copy_int64(res));
}

/* EX7c: module arena for the differential oracle. */
CAMLprim value ocaml_install_arena(value size) {
    CAMLparam1(size);
    uint64_t base = austral_install_arena(Int64_val(size));
    CAMLreturn(caml_copy_int64((int64_t)base));
}

CAMLprim value ocaml_arena_used(value unit) {
    CAMLparam1(unit);
    uint64_t used = austral_arena_used();
    CAMLreturn(caml_copy_int64((int64_t)used));
}

/* Execute function */
CAMLprim value ocaml_execute_function(value ptr) {
    CAMLparam1(ptr);
    int64_t res = execute_function((void*)Int64_val(ptr));
    CAMLreturn(caml_copy_int64(res));
}
/* Runtime primitives for JIT-compiled code */
void au_print_int(int64_t i) {
    printf("%ld\n", i);
    fflush(stdout);
}

void au_exit(int64_t code) {
    printf("Austral: Exit with code %ld\n", code);
}

void* au_alloc(int64_t size) {
    return austral_runtime_alloc(size);
}

void au_free(void* ptr) {
    austral_runtime_free(ptr);
}

CAMLprim value ocaml_execute_function_1(value ptr, value arg1) {
    CAMLparam2(ptr, arg1);
    int64_t res = execute_function_1((void*)Int64_val(ptr), Int64_val(arg1));
    CAMLreturn(caml_copy_int64(res));
}

CAMLprim value ocaml_execute_function_2(value ptr, value arg1, value arg2) {
    CAMLparam3(ptr, arg1, arg2);
    int64_t res = execute_function_2((void*)Int64_val(ptr), Int64_val(arg1), Int64_val(arg2));
    CAMLreturn(caml_copy_int64(res));
}

/* Austral->deltanet UNF translation (the S36-cycle kernel call): returns
   the AustralReport JSON as an OCaml string option, or None when the
   kernel/bridge is unavailable. */
CAMLprim value ocaml_austral_unf(value src) {
    CAMLparam1(src);
    CAMLlocal2(some, str);
    char* json = austral_unf_translate(String_val(src));
    if (json == NULL) {
        CAMLreturn(Val_int(0)); /* None */
    }
    str = caml_copy_string(json);
    cranelift_free_string(json);
    some = caml_alloc(1, 0);
    Store_field(some, 0, str);
    CAMLreturn(some); /* Some json */
}

/* Conversion check between two Austral fragments (the S36-cycle kernel
   call): returns the AustralDefeqReport JSON as an OCaml string option, or
   None when the kernel/bridge is unavailable. */
CAMLprim value ocaml_austral_defeq(value src_a, value src_b) {
    CAMLparam2(src_a, src_b);
    CAMLlocal2(some, str);
    char* json = austral_defeq_translate(String_val(src_a), String_val(src_b));
    if (json == NULL) {
        CAMLreturn(Val_int(0)); /* None */
    }
    str = caml_copy_string(json);
    cranelift_free_string(json);
    some = caml_alloc(1, 0);
    Store_field(some, 0, str);
    CAMLreturn(some); /* Some json */
}

/* UL4b: gate a placement plan the compiler built from its own lowering.
   Returns the verdict JSON as an OCaml string option, or None when the bridge
   could not answer (a refusal, never a pass). */
CAMLprim value ocaml_hardware_gate(value plan_json, value outdir) {
    CAMLparam2(plan_json, outdir);
    CAMLlocal2(some, str);
    char* json = hardware_bounds_gate(String_val(plan_json), String_val(outdir));
    if (json == NULL) {
        CAMLreturn(Val_int(0)); /* None */
    }
    str = caml_copy_string(json);
    cranelift_free_string(json);
    some = caml_alloc(1, 0);
    Store_field(some, 0, str);
    CAMLreturn(some); /* Some json */
}

/* The default machine/host profiles compiled into the bridge, as raw JSON;
   None when the bridge cannot say. */
CAMLprim value ocaml_hardware_default_machine_profile(value unit) {
    CAMLparam1(unit);
    CAMLlocal2(some, str);
    char* json = hardware_default_machine_profile();
    if (json == NULL) {
        CAMLreturn(Val_int(0)); /* None */
    }
    str = caml_copy_string(json);
    cranelift_free_string(json);
    some = caml_alloc(1, 0);
    Store_field(some, 0, str);
    CAMLreturn(some); /* Some json */
}

CAMLprim value ocaml_hardware_default_host_profile(value unit) {
    CAMLparam1(unit);
    CAMLlocal2(some, str);
    char* json = hardware_default_host_profile();
    if (json == NULL) {
        CAMLreturn(Val_int(0)); /* None */
    }
    str = caml_copy_string(json);
    cranelift_free_string(json);
    some = caml_alloc(1, 0);
    Store_field(some, 0, str);
    CAMLreturn(some); /* Some json */
}

/* Retrieve last JIT error as an OCaml string option */
CAMLprim value ocaml_cranelift_last_error(value unit) {
    CAMLparam1(unit);
    CAMLlocal2(some, str);
    const char* err = cranelift_last_error();
    if (err == NULL) {
        CAMLreturn(Val_int(0)); /* None */
    }
    str = caml_copy_string(err);
    cranelift_clear_error();
    some = caml_alloc(1, 0);
    Store_field(some, 0, str);
    CAMLreturn(some); /* Some err_string */
}
/* Cedar Policy Management */
CAMLprim value ocaml_cedar_load_policy(value policy_str) {
    CAMLparam1(policy_str);
    int64_t res = au_cedar_load_policy(String_val(policy_str));
    CAMLreturn(caml_copy_int64(res));
}

CAMLprim value ocaml_cedar_check_runtime(value p, value a, value r) {
    CAMLparam3(p, a, r);
    int64_t res = au_cedar_check_runtime(String_val(p), String_val(a), String_val(r));
    CAMLreturn(caml_copy_int64(res));
}

CAMLprim value ocaml_set_cell_jit_ptr(value desc, value jit) {
    CAMLparam2(desc, jit);
    au_set_cell_jit_ptr((void*)Int64_val(desc), (void*)Int64_val(jit));
    CAMLreturn(Val_unit);
}

CAMLprim value ocaml_cell_swap(value old_id, value new_desc) {
    CAMLparam2(old_id, new_desc);
    int res = au_cell_swap(Int64_val(old_id), (void*)Int64_val(new_desc));
    CAMLreturn(Val_int(res));
}

CAMLprim value ocaml_scheduler_dispatch(value unit) {
    CAMLparam1(unit);
    CAMLreturn(Val_unit);
}

CAMLprim value ocaml_au_alloc(value size) {
    CAMLparam1(size);
    void* ptr = malloc(Int64_val(size));
    CAMLreturn(caml_copy_int64((int64_t)ptr));
}

CAMLprim value ocaml_load(value ptr) {
    CAMLparam1(ptr);
    int64_t val = *(int64_t*)Int64_val(ptr);
    CAMLreturn(caml_copy_int64(val));
}

CAMLprim value ocaml_store(value ptr, value val) {
    CAMLparam2(ptr, val);
    *(int64_t*)Int64_val(ptr) = Int64_val(val);
    CAMLreturn(Val_unit);
}

/* Look up a previously compiled function by name. Returns 0 if not found. */
CAMLprim value ocaml_lookup_function(value name) {
    CAMLparam1(name);
    const char* name_str = String_val(name);
    void* ptr = lookup_function((const unsigned char*)name_str, strlen(name_str));
    CAMLreturn(caml_copy_int64((int64_t)ptr));
}

/* Install AllowAll authorizer (bypass manifest checks). */
CAMLprim value ocaml_set_allow_all(value unit) {
    CAMLparam1(unit);
    set_allow_all();
    CAMLreturn(Val_unit);
}

/* Bind unresolved imports instead of failing: used for code generation
   (`--target-type=c`), where the cell is linked and resolved at load. */
CAMLprim value ocaml_set_link_time_imports(value on) {
    CAMLparam1(on);
    set_link_time_imports(Bool_val(on));
    CAMLreturn(Val_unit);
}

/* Load a module manifest's grant set into the authorization engine. Returns
   1 on success, 0 on parse failure. */
CAMLprim value ocaml_load_auth_manifest(value manifest_str) {
    CAMLparam1(manifest_str);
    const char* s = String_val(manifest_str);
    int64_t ok = safestos_load_auth_manifest((const unsigned char*)s, strlen(s));
    CAMLreturn(caml_copy_int64(ok));
}

/* Hot-swap: replace entire JIT module with new binary. Returns entry ptr (0 on failure). */
CAMLprim value ocaml_swap_binary(value ir_data, value ir_len) {
    CAMLparam2(ir_data, ir_len);
    void* ptr = cranelift_swap_binary((const unsigned char*)String_val(ir_data), Int_val(ir_len));
    CAMLreturn(caml_copy_int64((int64_t)ptr));
}

/* List all compiled function names as a JSON string. */
CAMLprim value ocaml_list_function_names(value unit) {
    CAMLparam1(unit);
    char* json = list_compiled_function_names();
    if (json == NULL) {
        CAMLreturn(caml_copy_string("[]"));
    }
    value result = caml_copy_string(json);
    cranelift_free_string(json);
    CAMLreturn(result);
}
