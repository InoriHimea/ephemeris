//! Wasmtime `.epkg` sandbox runtime with linear memory cap, Fuel anti-infinite-loop budget,
//! `Pipeline JSON` executor, and capability-restricted Host Imports (`T3-10`).

use crate::epkg::{LoadedEpkg, PipelineDefinition, PipelineNode, PluginHostError};
use ephemeris_plugin_sdk::PluginManifest;
use std::sync::{Arc, Mutex};
use wasmtime::{Caller, Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};

/// Trace event recorded when a sandboxed Wasm plugin invokes capability-restricted Host Imports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxHostCall {
    VisionScanGrid,
    LedgerQueryAssets,
    GuardedNavigatePipeline(i32),
    GuardedSelectCell(i32),
    GuardedCommitVerify(i32),
}

struct SandboxStoreState {
    limits: StoreLimits,
    manifest: PluginManifest,
    calls: Arc<Mutex<Vec<SandboxHostCall>>>,
}

/// Wasmtime sandbox host executing untrusted or official `.epkg` `logic.wasm` modules.
///
/// Security invariants (`ipc-and-plugin-abi.md` §4.2):
/// - Memory hard limit from `manifest.runtime.memory_limit_mb`
/// - CPU Fuel budget from `manifest.runtime.fuel_per_tick` (traps infinite loops!)
/// - Only exposes `ephemeris_vision`, `ephemeris_ledger`, and `ephemeris_guarded_hal` imports
/// - NEVER exposes `unlock_asset`, filesystem, or network imports!
pub struct WasmPluginSandbox {
    engine: Engine,
    module: Module,
    epkg: LoadedEpkg,
}

impl WasmPluginSandbox {
    /// Compiles a verified `LoadedEpkg`'s `logic.wasm` with Fuel metering enabled.
    pub fn from_epkg(epkg: LoadedEpkg) -> Result<Self, PluginHostError> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config).map_err(|e| PluginHostError::WasmError(e.to_string()))?;
        let module = Module::new(&engine, &epkg.wasm_bytes)
            .map_err(|e| PluginHostError::WasmError(e.to_string()))?;
        Ok(Self {
            engine,
            module,
            epkg,
        })
    }

    pub fn manifest(&self) -> &PluginManifest {
        &self.epkg.manifest
    }

    pub fn is_unsigned_dev(&self) -> bool {
        self.epkg.is_unsigned_dev
    }

    pub fn get_pipeline(&self, pipeline_id: &str) -> Option<&PipelineDefinition> {
        self.epkg.pipelines.get(pipeline_id)
    }

    /// Executes a declarative `PipelineDefinition` via a caller-provided step callback.
    pub fn run_pipeline<F>(
        &self,
        pipeline_id: &str,
        mut on_node: F,
    ) -> Result<usize, PluginHostError>
    where
        F: FnMut(&PipelineNode) -> Result<(), String>,
    {
        let pipeline = self.epkg.pipelines.get(pipeline_id).ok_or_else(|| {
            PluginHostError::PipelineError(format!("pipeline '{pipeline_id}' not found in .epkg"))
        })?;
        for node in &pipeline.steps {
            on_node(node).map_err(PluginHostError::PipelineError)?;
        }
        Ok(pipeline.steps.len())
    }

    /// Invokes an exported `() -> i32` entrypoint (e.g. `ephemeris_plan` or `ephemeris_tick`)
    /// inside a fresh resource-bounded Wasmtime store, enforcing memory cap, fuel budget,
    /// and declared `[permissions]`.
    pub fn invoke_tick(
        &self,
        export_name: &str,
    ) -> Result<(i32, Vec<SandboxHostCall>), PluginHostError> {
        let max_bytes = (self.epkg.manifest.runtime.memory_limit_mb.max(1) as usize) * 1024 * 1024;
        let limits = StoreLimitsBuilder::new().memory_size(max_bytes).build();
        let calls = Arc::new(Mutex::new(Vec::new()));

        let mut store = Store::new(
            &self.engine,
            SandboxStoreState {
                limits,
                manifest: self.epkg.manifest.clone(),
                calls: Arc::clone(&calls),
            },
        );
        store.limiter(|s| &mut s.limits);
        store
            .set_fuel(self.epkg.manifest.runtime.fuel_per_tick.max(1))
            .map_err(|e| PluginHostError::WasmError(e.to_string()))?;

        let mut linker: Linker<SandboxStoreState> = Linker::new(&self.engine);

        // Capability-gated Host Imports (strictly matching ipc-and-plugin-abi.md §4.2)
        linker
            .func_wrap(
                "ephemeris_vision",
                "capture_and_scan_grid",
                |caller: Caller<'_, SandboxStoreState>| -> i32 {
                    if !caller.data().manifest.permissions.vision_read {
                        return -1;
                    }
                    caller
                        .data()
                        .calls
                        .lock()
                        .unwrap()
                        .push(SandboxHostCall::VisionScanGrid);
                    0
                },
            )
            .map_err(|e| PluginHostError::WasmError(e.to_string()))?;

        linker
            .func_wrap(
                "ephemeris_ledger",
                "query_latest_assets",
                |caller: Caller<'_, SandboxStoreState>| -> i32 {
                    if !caller.data().manifest.permissions.ledger_read {
                        return -1;
                    }
                    caller
                        .data()
                        .calls
                        .lock()
                        .unwrap()
                        .push(SandboxHostCall::LedgerQueryAssets);
                    0
                },
            )
            .map_err(|e| PluginHostError::WasmError(e.to_string()))?;

        linker
            .func_wrap(
                "ephemeris_guarded_hal",
                "navigate_pipeline",
                |caller: Caller<'_, SandboxStoreState>, pipe_idx: i32| -> i32 {
                    if !caller.data().manifest.permissions.hal_guarded_input {
                        return -1;
                    }
                    caller
                        .data()
                        .calls
                        .lock()
                        .unwrap()
                        .push(SandboxHostCall::GuardedNavigatePipeline(pipe_idx));
                    0
                },
            )
            .map_err(|e| PluginHostError::WasmError(e.to_string()))?;

        linker
            .func_wrap(
                "ephemeris_guarded_hal",
                "select_grid_cell",
                |caller: Caller<'_, SandboxStoreState>, cell_idx: i32| -> i32 {
                    if !caller.data().manifest.permissions.hal_guarded_input {
                        return -1;
                    }
                    caller
                        .data()
                        .calls
                        .lock()
                        .unwrap()
                        .push(SandboxHostCall::GuardedSelectCell(cell_idx));
                    0
                },
            )
            .map_err(|e| PluginHostError::WasmError(e.to_string()))?;

        linker
            .func_wrap(
                "ephemeris_guarded_hal",
                "commit_with_dialog_verify",
                |caller: Caller<'_, SandboxStoreState>, count: i32| -> i32 {
                    if !caller.data().manifest.permissions.hal_guarded_input {
                        return -1;
                    }
                    caller
                        .data()
                        .calls
                        .lock()
                        .unwrap()
                        .push(SandboxHostCall::GuardedCommitVerify(count));
                    0
                },
            )
            .map_err(|e| PluginHostError::WasmError(e.to_string()))?;

        let instance = linker
            .instantiate(&mut store, &self.module)
            .map_err(|e| PluginHostError::WasmError(format!("instantiate failed: {e}")))?;

        let func = instance
            .get_typed_func::<(), i32>(&mut store, export_name)
            .map_err(|e| {
                PluginHostError::WasmError(format!("missing export '{export_name}': {e}"))
            })?;

        let rc = func
            .call(&mut store, ())
            .map_err(|e| PluginHostError::WasmError(format!("wasm trap/fuel exhausted: {e}")))?;

        let recorded = calls.lock().unwrap().clone();
        Ok((rc, recorded))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epkg::{
        load_epkg_bytes, pack_epkg_bytes, PluginTrustPolicy, CONFIG_SCHEMA_ENTRY, MANIFEST_ENTRY,
    };
    use ed25519_dalek::SigningKey;
    use rand::rngs::OsRng;
    use std::collections::BTreeMap;

    fn sample_manifest_toml(fuel: u64) -> Vec<u8> {
        format!(
            r#"
schema_version = 1
plugin_id = "fgo-card-seller"
name = "FGO 灵基变还安全清仓"
version = "1.0.0"
kind = "feature"
game_id = "game-fgo-cn"
min_core_version = "0.5.0"
requires = ["game-fgo-cn >= 1.0.0"]
author = "Ephemeris Official"
license = "MIT OR Apache-2.0"

[runtime]
entry_wasm = "logic.wasm"
memory_limit_mb = 16
fuel_per_tick = {fuel}

[permissions]
vision_read = true
ledger_read = true
ledger_submit_pending = true
hal_guarded_input = true
"#
        )
        .into_bytes()
    }

    #[test]
    fn ed25519_signed_epkg_loads_runs_host_imports_and_traps_infinite_loop_via_fuel() {
        let signing_key = SigningKey::generate(&mut OsRng);
        let verifying_key = signing_key.verifying_key();

        // WAT compiled directly by wasmtime::Module::new (wasmtime accepts WAT bytes natively!)
        let wat_good = br#"
        (module
            (import "ephemeris_vision" "capture_and_scan_grid" (func $scan (result i32)))
            (import "ephemeris_guarded_hal" "select_grid_cell" (func $sel (param i32) (result i32)))
            (func (export "ephemeris_tick") (result i32)
                (drop (call $scan))
                (drop (call $sel (i32.const 3)))
                (i32.const 42)
            )
            (func (export "infinite_loop") (result i32)
                (loop $l
                    (br $l)
                )
                (i32.const 0)
            )
        )"#;

        let mut files = BTreeMap::new();
        files.insert(MANIFEST_ENTRY.into(), sample_manifest_toml(10_000));
        files.insert(
            CONFIG_SCHEMA_ENTRY.into(),
            br#"{"type":"object","properties":{"dry_run":{"type":"boolean"}}}"#.to_vec(),
        );
        files.insert(
            "pipelines/burn_flow.json".into(),
            br#"{"pipeline_id":"burn_flow","steps":[{"action":"tap_anchor","x":1715.0,"y":1008.0}]}"#.to_vec(),
        );
        files.insert("logic.wasm".into(), wat_good.to_vec());

        // 1. Unsigned package rejected in strict mode, accepted in dev mode
        let unsigned_bytes = pack_epkg_bytes(&files, None).unwrap();
        assert!(matches!(
            load_epkg_bytes(
                &unsigned_bytes,
                &PluginTrustPolicy::strict(vec![verifying_key])
            ),
            Err(PluginHostError::UnsignedPluginRejected)
        ));
        let dev_loaded = load_epkg_bytes(
            &unsigned_bytes,
            &PluginTrustPolicy::developer_mode(vec![verifying_key]),
        )
        .unwrap();
        assert!(dev_loaded.is_unsigned_dev);

        // 2. Signed package passes strict Ed25519 verification
        let signed_bytes = pack_epkg_bytes(&files, Some(&signing_key)).unwrap();
        let loaded = load_epkg_bytes(
            &signed_bytes,
            &PluginTrustPolicy::strict(vec![verifying_key]),
        )
        .unwrap();
        assert!(!loaded.is_unsigned_dev);

        // 3. Untrusted key rejects valid signature
        let wrong_key = SigningKey::generate(&mut OsRng).verifying_key();
        assert!(matches!(
            load_epkg_bytes(&signed_bytes, &PluginTrustPolicy::strict(vec![wrong_key])),
            Err(PluginHostError::InvalidSignature(_))
        ));

        // 4. Execute sandboxed wasm entrypoint & verify Host Imports + Pipeline JSON + Fuel trap
        let sandbox = WasmPluginSandbox::from_epkg(loaded).unwrap();
        let (rc, calls) = sandbox.invoke_tick("ephemeris_tick").unwrap();
        assert_eq!(rc, 42);
        assert_eq!(
            calls,
            vec![
                SandboxHostCall::VisionScanGrid,
                SandboxHostCall::GuardedSelectCell(3),
            ]
        );

        let steps = sandbox.run_pipeline("burn_flow", |_| Ok(())).unwrap();
        assert_eq!(steps, 1);

        // Infinite loop MUST trap via Fuel exhaustion instead of hanging!
        assert!(matches!(
            sandbox.invoke_tick("infinite_loop"),
            Err(PluginHostError::WasmError(_))
        ));
    }
}
