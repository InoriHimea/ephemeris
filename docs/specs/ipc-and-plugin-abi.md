# Ephemeris 底层规格书（二）：本地 IPC、共享内存纹理环与 `.epkg` 插件 ABI 协议

- **所属基线**：`spec-v1.1.0`
- **归属模块**：`crates/core-ipc`、`crates/core-bridge`、`crates/core-plugin-host`、`crates/ephemeris-plugin-sdk`（`MIT / Apache-2.0` 双协议）
- **核心目标**：定义前后台解耦守护进程 `ephemerisd` 与 Flutter 桌面控制台 / CLI 之间的控制与零拷贝画面通信协议，以及面向官方与社区多游戏插件的 `.epkg` 打包规范与安全 Host ABI。

---

## 一、 `ephemerisd` 本地 IPC 控制协议 (`core-ipc`)

### 1.1 传输通道与生命周期托管
- **端点命名**：
  - Windows：Named Pipe `\\.\pipe\ephemerisd-v1-<current_user_sid_hash>`（仅限当前用户 ACL 读写，防止同机其他用户越权控制）；
  - Linux / macOS（CI 与调试）：Unix Domain Socket `$XDG_RUNTIME_DIR/ephemeris/ephemerisd-v1.sock`（权限 `0600`）。
- **消息帧格式**：4 字节小端无符号长度前缀（`u32 LE`，上限 `16 MiB`）+ UTF-8 JSON-RPC 2.0 载荷。
- **自动拉起与优雅分离（Auto-Spawn & Detach）**：
  1. Flutter 客户端启动时先尝试连接端点并调用 `daemon.ping`；
  2. 若连接失败，客户端以无控制台窗口模式（Windows `CREATE_NO_WINDOW | DETACHED_PROCESS`）拉起同目录 `ephemerisd.exe --managed`，等待最多 `3s` 直至端点就绪；
  3. 当用户关闭 Flutter 窗口时，若用户选择「后台驻留退出 UI」，客户端发送 `preview.unsubscribe_all` 后断开管道，**不发送 `daemon.shutdown`**，`ephemerisd` 继续按内置 Cron 与现有多开会话静默运行；
  4. 当再次打开 Flutter 或执行 `ephemeris-cli status` 时，自动重连并调用 `session.list` 完整恢复所有多开会话状态。

### 1.2 核心 RPC 方法清单（Control Plane）

| RPC 方法 | 参数摘要 | 返回值 / 语义 |
| :--- | :--- | :--- |
| `daemon.ping` | `{}` | `{ version, protocol_ver, pid, uptime_ms, dev_mode }` |
| `daemon.shutdown` | `{ force: bool }` | 若存在活跃写入会话且 `force=false` 则拒绝，否则安全停机 |
| `device.discover` | `{}` | 枚举本机 MuMu 12 实例、雷电 9 实例与已连接 ADB 手机列表 |
| `session.start` | `{ account_profile_id, task_chain: [PluginTask] }` | 启动独立多开会话，返回 `session_id`（同设备互斥） |
| `session.pause` / `session.resume` | `{ session_id }` | 单会话暂停 / 恢复 |
| `session.stop` | `{ session_id }` | 优雅中止单会话并撤销其未用 `Quota Token` |
| `session.panic_stop_all` | `{ reason }` | 全局急停（绑定全局热键 `F12`），瞬间冻结全部并发会话触控 |
| `session.list` | `{}` | 返回所有活跃/最近会话摘要与实时状态机节点 |
| `preview.subscribe` | `{ session_id, target_fps: 30, with_roi_overlay: true }` | 返回 `{ shm_name, width, height, slot_count, stride }`，开启该会话共享内存帧写入 |
| `preview.unsubscribe` | `{ session_id }` | 停止该会话共享内存写入，恢复 0 预览开销 |
| `ledger.list_pending_actions` | `{ account_profile_id }` | 拉取高阶待办队列（`4★/5★` 升宝/满破/变还、圣杯等） |
| `ledger.approve_action` | `{ action_id, user_confirm_nonce }` | 用户在 UI 点击二次确认按钮后签发 `Quota Token` 并排入执行 |
| `ledger.reject_action` | `{ action_id }` | 忽略/拒绝该待办项 |
| `plugin.list` / `plugin.install` | `{ epkg_path }` | 校验 Ed25519 签名（或开发者模式）并热加载插件与 `config.schema.json` |
| `cron.upsert` / `cron.list` | `{ schedule }` | 增改删某账号档案的定时巡检计划 |
| `assets.sync` | `{ game_id, mode: "cdn" \| "local_builder", proxy_url? }` | 触发卡库特征包与千里眼表更新 |

### 1.3 守护进程主动推送事件流（JSON-RPC Notifications）
- `event.session_state_changed`：会话状态、当前执行步、进度百分比；
- `event.frame_ready`：`{ session_id, slot_index, frame_seq, roi_boxes: [...] }`（通知 `core-bridge` 标记 Flutter 纹理脏帧并绘制识别调试框）；
- `event.pending_action_created`：发现高阶待办需人工二次确认（同步触发 Windows Toast + Webhook 推送）；
- `event.panic_stop`：触发确认框缩略图偏差熔断或未知严重异常（附审计截图路径与原因）。

---

## 二、 OS 共享内存 RGBA 纹理环协议（Zero-Encode Preview）

为了在 `ephemerisd` 与 Flutter 控制台分进程运行时，依然保持 `< 2%` CPU 占用的 30~60fps 零编码实时预览，每个被订阅的 `session_id` 分配一块独立共享内存映射对象（Windows `Local\ephemeris_shm_<session_id>` / Linux `/ephemeris_shm_<session_id>`）：

```text
+-------------------------------------------------------------------+
| SharedMemoryHeader (64 bytes, 64-byte aligned)                    |
|  magic: [u8; 8] = b"EPHRGBA1"                                     |
|  width: u32       (如 1920)                                       |
|  height: u32      (如 1080)                                       |
|  stride: u32      (width * 4)                                     |
|  slot_count: u32  (固定 3，三重缓冲防撕裂)                         |
|  latest_slot: AtomicU32   (Acquire/Release 原子写入最新完成槽索引) |
|  frame_seq: AtomicU64     (单调递增帧号)                           |
|  reserved: [u8; 28]                                               |
+-------------------------------------------------------------------+
| Slot 0: RGBA8888 raw pixels (width * height * 4 bytes, ~8.3 MB)   |
+-------------------------------------------------------------------+
| Slot 1: RGBA8888 raw pixels (~8.3 MB)                             |
+-------------------------------------------------------------------+
| Slot 2: RGBA8888 raw pixels (~8.3 MB)                             |
+-------------------------------------------------------------------+
```

- **写入端（`ephemerisd`）**：仅在 `preview_subscribers > 0` 时写入 `(latest_slot + 1) % 3` 槽位，使用 `Ordering::Release` 更新 `latest_slot` 与 `frame_seq`，发送轻量 `event.frame_ready`；
- **读取端（Flutter `core-bridge`）**：收到 `event.frame_ready` 后调用 `FlutterDesktopTextureRegistrar::MarkExternalTextureFrameAvailable(texture_id)`，回调中以 `Ordering::Acquire` 直接把对应 Slot 原始指针交给 Direct3D / Skia，全程**零 PNG/JPEG/H.264 编解码**。

---

## 三、 `.epkg` 插件包规范与签名信任机制

每个 `.epkg` 本质上是一个带确定性文件序的 ZIP 归档包：

```text
fgo-card-seller-1.0.0.epkg
├── manifest.toml            # 插件元信息、底座依赖与最小权限声明
├── config.schema.json       # JSON Schema (Draft 2020-12)，Flutter 控制台据此动态渲染表单
├── pipelines/               # 声明式 UI 导航与状态跳转节点 JSON
│   └── burn_flow.json
├── logic.wasm               # 编译自 Rust (wasm32-wasip2 / wasm32-unknown-unknown) 的策略模块
├── assets/                  # 插件专属局部图标模板与逻辑 ROI 定义
└── signature.ed25519        # 对上述所有文件按路径排序计算 SHA-256 清单后的 Ed25519 签名
```

### 3.1 `manifest.toml` 示例

```toml
schema_version = 1
plugin_id = "fgo-card-seller"
name = "FGO 灵基变还安全清仓"
version = "1.0.0"
kind = "feature"                      # "game_base" | "feature"
game_id = "game-fgo-cn"
min_core_version = "0.5.0"
requires = ["game-fgo-cn >= 1.0.0", "fgo-inventory-scanner >= 1.0.0"]
author = "Ephemeris Official"
license = "MIT OR Apache-2.0"

[runtime]
entry_wasm = "logic.wasm"
memory_limit_mb = 64                  # Wasmtime 线性内存硬上限
fuel_per_tick = 5_000_000             # 防止死循环卡死会话的 Wasm Fuel 预算

[permissions]
vision_read = true                    # 允许查询识别结果与网格快照
ledger_read = true                    # 允许读取本账号双仓账本与图鉴元数据
ledger_submit_pending = true          # 允许向高阶待办队列提交待用户确认项
hal_guarded_input = true              # 允许通过受控引擎发起安全选卡与点击
# 注意：权限模型根本不存在 "unlock_asset"、"raw_filesystem" 或 "raw_network" 权限！
```

### 3.2 `config.schema.json` 到 Flutter 动态控件映射约定
Flutter 控制台通过 `x-ui-widget` 扩展字段渲染原生表单：
- `type: "boolean"` ➔ `SwitchListTile`
- `type: "integer"` + `minimum/maximum` ➔ `Slider` / 步进计数器
- `type: "string"` + `enum` ➔ `SegmentedButton` / `DropdownMenu`（如 3★ 礼装去向：`["feed_ce_bomb", "burn_mana_prism", "keep"]`）
- `x-ui-widget: "asset_whitelist_picker"` ➔ 打开 Ephemeris 原生图鉴多选弹窗（供用户配置 5★ 礼装白名单或额外保留复制人数 `M`）。

### 3.3 签名校验与开发者模式
- 默认加载策略：使用编译内置的官方/受信根公钥验证 `signature.ed25519`，验签失败直接拒绝加载；
- **开发者模式**：用户于设置页显式开启「开发者模式（允许本地未签名插件）」后，可加载本地调试 `.epkg`，并在 UI 顶部持久显示黄色「DEV UNSIGNED PLUGIN」状态徽标。

---

## 四、 `ephemeris-plugin-sdk` 统一契约（Rust Trait & Wasm Host ABI）

`crates/ephemeris-plugin-sdk` 独立采用 **`MIT / Apache-2.0`** 双协议。官方插件在 M1–M2 直接以 Rust Trait 编译期直挂，M3 起同一套业务代码编译为 `logic.wasm` 运行于 `wasmtime` 沙箱，**业务代码零重写**。

### 4.1 统一插件接口契约（概念 Rust 定义）

```rust
pub trait EphemerisPlugin: Send + Sync {
    fn manifest(&self) -> &PluginManifest;

    /// 每次会话调度执行前初始化并校验用户配置
    fn validate_config(&self, config: &serde_json::Value) -> Result<(), PluginError>;

    /// 执行一次只读规划：读取当前账号双仓账本，产出：
    /// 1) 可自动执行的低阶计划 (LowTierPlan)
    /// 2) 需用户在看板显式二次确认的高阶待办 (Vec<PendingHighTierAction>)
    fn plan(&self, ctx: &dyn HostReadContext) -> Result<ExecutionPlan, PluginError>;

    /// 执行一个已获准的计划步骤（低阶自动步骤，或已拿到用户批准 Quota Token 的高阶步骤）
    fn execute_step(
        &self,
        ctx: &mut dyn HostGuardedContext,
        step: &ApprovedStep,
    ) -> Result<StepOutcome, PluginError>;
}
```

### 4.2 Wasmtime Host ABI 安全边界（Capability-Based Imports）

宿主仅向插件暴露以下受控原语，**从 ABI 层面物理根除越界可能**：

| Host 模块 | 暴露函数 | 安全护栏与约束 |
| :--- | :--- | :--- |
| `ephemeris:vision` | `capture_and_scan_grid(profile_hint)`<br/>`detect_template(template_id, roi)`<br/>`ocr_region(roi, charset)` | 只读视觉返回；任何相似度 `< 0.995` 的网格槽由宿主强制标记 `asset_id = "__unknown__"` 与 `is_locked = true` |
| `ephemeris:ledger` | `query_latest_assets(container_id)`<br/>`get_catalog_meta(asset_id)`<br/>`submit_pending_high_tier(action)` | 严格限定在当前会话的 `account_profile_id` 分区内；插件只能提交高阶待办，**无权自行将其改为 `APPROVED` 或自签 `Quota Token`** |
| `ephemeris:guarded_hal` | `navigate_pipeline(pipeline_id)`<br/>`select_grid_cells(cell_indices, token_id)`<br/>`commit_with_dialog_verify(expected_items, token_id)` | **核心物理防线**：<br/>1. 宿主在 `select_grid_cells` 内部自动检测路径中是否含保护卡/未锁高星/未知卡，存在即自动执行 **Drag-to-Tap Fallback（降级逐张单点）**；<br/>2. 每选中 1 张卡由宿主原子核销 `Quota Token`；<br/>3. `commit_with_dialog_verify` 强制执行确认弹窗缩略图 1:1 复核，偏差即刻 `Panic Stop` |
| **永久禁止项** | ❌ `unlock_asset`<br/>❌ `raw_unverified_confirm_tap`<br/>❌ `fs_open` / `net_connect` | **ABI 中永久不定义此类函数**，任何恶意或存在 Bug 的插件在物理上无法解锁锁定卡牌、无法绕过确认框复核、无法窃取宿主机文件 |
