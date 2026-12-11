//! Plugin host supporting static Rust Trait plugins (`M1-M2`) and Wasmtime `.epkg`
//! sandboxes with Ed25519 signature verification (`M3+`).

pub mod epkg;
pub mod sandbox;

pub use ephemeris_plugin_sdk;
pub use epkg::{
    compute_epkg_digest, load_epkg_bytes, load_epkg_file, pack_epkg_bytes, write_epkg_file,
    LoadedEpkg, PipelineDefinition, PipelineNode, PluginHostError, PluginTrustPolicy,
};
pub use sandbox::{SandboxHostCall, WasmPluginSandbox};
