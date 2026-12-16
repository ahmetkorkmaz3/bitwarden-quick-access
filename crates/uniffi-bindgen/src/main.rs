//! The uniffi binding generator of this workspace (same uniffi version as `quickvault-ffi`).
//! `scripts/build-core.sh` runs it to write the Swift bindings.

fn main() {
    uniffi::uniffi_bindgen_main()
}
