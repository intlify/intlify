// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use napi_derive::napi;

#[napi(object)]
pub struct JsNativeSnapshotResult {
    pub bytes: napi::bindgen_prelude::Uint8Array,
    pub roots: Vec<u32>,
    pub execution: Option<String>,
    pub degraded: Option<bool>,
}
