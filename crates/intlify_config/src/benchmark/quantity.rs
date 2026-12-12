// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The exact quantity types the benchmark harness records, from 017's
//! `UInt64` and `PositiveUInt64` domains. Their representations belong to
//! `intlify_shared_json`.

// The enclosing module already carries `allow(dead_code)` because parts of the
// harness compile only under the non-default benchmark feature. Re-exported
// names need the matching allowance for the same reason.
#[allow(unused_imports)]
pub(super) use intlify_shared_json::quantity::{Quantity, Repetitions};
