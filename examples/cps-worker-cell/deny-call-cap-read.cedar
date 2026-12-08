// deny-call-cap-read.cedar — the per-symbol control for the capability cell.
//
// `CapRead.aum` imports both `au_alloc` and `au_cap_read`. This policy permits
// the cell to run and permits the heap call, so the only thing it withholds is
// the capability read itself. `avm-pkg load` must refuse with
// `EPERM: capability denied for action "Call:au_cap_read"` before any
// executor exists.
permit(principal, action, resource);
forbid(principal, action == Action::"Call:au_cap_read", resource);
