# Ephemeris 插件开发指南（`ephemeris-plugin-sdk`）

## 1. 协议与安全边界

- 核心引擎（`ephemerisd`、`core-*`、`apps/windows-client`）采用 **`AGPL-3.0`**；
- **`crates/ephemeris-plugin-sdk`** 采用 **`MIT OR Apache-2.0`** 双协议，社区开发者可使用任意开源或商业兼容协议开发第三方游戏插件并打包为 `.epkg`。
- **物理安全边界**：`HostReadContext` 与 `HostGuardedContext` 永久不暴露 `unlock_asset`、`raw_unverified_confirm_tap`、原始文件系统或网络访问能力。

## 2. 实现 `EphemerisPlugin` Trait

参考完整示例模板：[examples/sample-plugin/src/lib.rs](../examples/sample-plugin/src/lib.rs)。

```rust
use ephemeris_plugin_sdk::{
    ApprovedStep, EphemerisPlugin, ExecutionPlan, HostGuardedContext, HostReadContext,
    PluginError, PluginManifest, StepOutcome,
};
```

核心生命周期：
1. `validate_config(&self, config)`：按 `config.schema.json` 校验用户配置；
2. `plan(&self, ctx: &dyn HostReadContext)`：纯只读读取本账号双仓账本与静态图鉴，输出 `LowTierPlan` 与 `Vec<PendingHighTierAction>`；
3. `execute_step(&self, ctx: &mut dyn HostGuardedContext, step)`：通过 `navigate_pipeline`、`select_grid_cells`（自动触发拖拽安检与配额扣减）及 `commit_with_dialog_verify`（强制确认框 1:1 缩略图复核）安全执行。

## 3. 编译 Wasm 与 `.epkg` 打包验签

```bash
# 编译插件 SDK 与自定义插件至 wasm32-unknown-unknown
cargo check -p ephemeris-plugin-sdk --target wasm32-unknown-unknown
```

`.epkg` 为按路径排序的确定性 ZIP 归档包：
- `manifest.toml`：声明 `memory_limit_mb`、`fuel_per_tick` 与最小 `[permissions]`；
- `config.schema.json`：Flutter 控制台动态渲染原生表单（支持 `x-ui-widget: "asset_whitelist_picker"`）；
- `pipelines/*.json`：声明式界面导航节点；
- `logic.wasm`：运行于 Wasmtime 沙箱的业务逻辑；
- `signature.ed25519`：对所有文件内容按路径排序计算 SHA-256 后的 Ed25519 签名（本地调试可启动 `ephemerisd --dev-mode` 加载未签名包）。
