# Ephemeris（星历）研发任务规划（TODO & Execution Backlog）

- **对应基线**：`spec-v1.1.0` · 功能追溯源：[feature.md](feature.md)
- **研发协作流**：Linux 宿主机编写并单测跨平台 Rust 核心 + `MockReplay` 回归 ➔ GitHub Actions 自动构建 Windows 安装包 ➔ 本地 Windows 机联调 MuMu 12 / 雷电 9 / Android 手机直连
- **平台标记说明**：`[Linux]` 当前开发机直接开发测试 · `[Windows/CI]` 通过条件编译与 GitHub Actions 构建并在本地 Windows 机实机联调 · `[Cross]` 跨平台通用

---

## 里程碑总览与放行门禁（Milestone Gates）

| 阶段 | 目标版本 | 核心交付物 | 阶段放行门禁（Exit Gate） |
| :--- | :---: | :--- | :--- |
| **Phase 0** | `bootstrap` | Linux Rust 工具链、Cargo Workspace、双协议声明、GitHub Actions CI | `cargo test --workspace` 全绿；Windows CI 编译产物成功生成 |
| **M1** | `v0.1.0-alpha` | `ephemerisd` 守护进程、IPC/共享内存纹理环、多开四通道 HAL、Flutter 监控台 | MuMu 12 / 雷电 9 / 手机 Scrcpy 稳定实时预览（CPU `< 2%`），`16:9` 标定与 `F12` 急停验证通过 |
| **M2** | `v0.2.0-alpha` | `fgo-cn-asset-builder`、通用 SQLite 账本、共享 ONNX 视觉与双仓只读盘点 | 纯只读扫完现行所持 + 灵基保管室，卡牌与状态实测识别准确率 `≥ 99.9%`（零写入点击） |
| **M3** | `v0.5.0-beta` | 两级安全护栏（`Quota Token` / 拖拽降级 / 1:1 复核）、Cron 调度、`.epkg` Wasm 沙箱 | `MockReplay` 对抗测试 100% 拦截误删/篡改确认框；`.epkg` 验签与动态表单端到端跑通 |
| **M4** | `v1.0.0` | FGO 国服初版全功能（喂种火/再临/升宝/搓小丸子/高低星变还）与双通道更新 | 三种设备 + 多开并发 Dry-Run 与实机压测零越界事故，正式发布 `v1.0.0` |

---

## Phase 0：开发环境、Workspace 脚手架与 CI 基础设施

- [ ] **T0-01** `[Linux]` 安装当前 Rocky Linux 10.3 开发工具链：`gcc`、`pkg-config`、`sqlite-devel`、`openssl-devel`、`rustup`（`stable` + `clippy` + `rustfmt` + `wasm32-unknown-unknown` 目标）
- [ ] **T0-02** `[Cross]` 写入开源双协议文件：根目录 `LICENSE`（`AGPL-3.0`）以及 `crates/ephemeris-plugin-sdk/LICENSE-MIT` + `LICENSE-APACHE`
- [ ] **T0-03** `[Cross]` 初始化根 `Cargo.toml` Workspace 与 crate 骨架：
  - `crates/ephemeris-plugin-sdk`（`MIT OR Apache-2.0`）
  - `crates/{core-hal,core-vision,core-ledger,core-engine,core-plugin-host,core-ipc,ephemerisd,ephemeris-cli,core-bridge}`
  - `plugins/{game-fgo-cn,fgo-inventory-scanner,fgo-card-enhancer,fgo-card-seller}`
  - `tools/fgo-cn-asset-builder`
- [ ] **T0-04** `[Cross]` 搭建 GitHub Actions 工作流（`.github/workflows/`）：
  - `ci-linux-core.yml`：`cargo fmt --check` + `cargo clippy -- -D warnings` + `cargo test --workspace`
  - `ci-windows-build.yml`：Windows Runner 编译 `ephemerisd.exe`、`ephemeris-cli.exe` 与 Flutter Desktop Windows x64 包并归档 Artifact
  - `asset-fgo-cn-daily.yml`：每日定时执行 `fgo-cn-asset-builder` 并发布 `.ephpack` 至 GitHub Releases

---

## Milestone 1（`v0.1.0-alpha`）：守护进程底座、多开四通道 HAL 与实时预览

### 1.1 插件 SDK 与统一基础类型（`crates/ephemeris-plugin-sdk`）
- [ ] **T1-01** `[Linux]` 定义跨平台通用基础类型：`LogicalPoint(1920×1080)`、`LogicalRect`、`ViewportTransform`、`SessionId`、`AccountProfileId`、`AssetRecord`、`PluginManifest` `[FEAT-PLUG-01]`
- [ ] **T1-02** `[Linux]` 定义 `EphemerisPlugin` Trait、`HostReadContext` 与 `HostGuardedContext`（严格按 `ipc-and-plugin-abi.md` 物理不暴露任何 `unlock_asset` 方法） `[FEAT-PLUG-01] [FEAT-SAFE-01]`

### 1.2 四通道设备驱动与 `16:9` 视口标定（`crates/core-hal`）
- [ ] **T1-03** `[Linux]` 定义统一异步 `DeviceDriver` Trait（`capture_rgba_frame` / `tap` / `swipe` / `long_press_drag_polyline` / `device_info`）与多实例发现接口 `DeviceEnumerator` `[FEAT-CORE-02]`
- [ ] **T1-04** `[Linux]` 实现 `16:9` 视口自动标定器（支持 `16:9`、`20:9`、`21:9` 左右装饰边与 `4:3` 上下黑边自动检测裁剪及双向坐标映射，补齐全分辨率单元测试） `[FEAT-HAL-04]`
- [ ] **T1-05** `[Linux]` 实现 **`Driver::MockReplay`**（按目录序列回放 PNG/RGBA 帧、录制全部触控/拖拽轨迹、支持确定性契约断言） `[FEAT-HAL-05]`
- [ ] **T1-06** `[Windows/CI]` 实现 **`Driver::MuMu12`**（`#[cfg(target_os = "windows")]` 动态加载 `external_renderer_ipc.dll` / `nemu_ipc`，按 `instance_index` 共享内存抓帧 `< 8ms` 与最小化后台连续触控） `[FEAT-HAL-01]`
- [ ] **T1-07** `[Windows/CI]` 实现 **`Driver::LDPlayer9`**（`ldconsole list2` 实例发现 + Windows `WGC` 硬件抓窗 `< 12ms` + 后台触控消息流注入 + 最小化冻结检测提醒） `[FEAT-HAL-02]`
- [ ] **T1-08** `[Windows/CI]` 实现 **`Driver::AndroidDirect`**（USB / 无线 ADB 设备枚举、免安装推送微型 `scrcpy-server` 至 `/data/local/tmp`、H.264/RGBA 高速流解码与 `INJECT_TOUCH_EVENT` 连续长按折线拖拽注入） `[FEAT-HAL-03]`

### 1.3 本地 IPC、共享内存纹理环与 `ephemerisd` 守护进程（`core-ipc` / `ephemerisd` / `ephemeris-cli`）
- [ ] **T1-09** `[Cross]` 实现 `core-ipc` 长度前缀 JSON-RPC 2.0 通信层（Windows Named Pipe `\\.\pipe\ephemerisd-v1-<sid>` + Linux UDS 权限 `0600`） `[FEAT-CORE-01]`
- [ ] **T1-10** `[Cross]` 实现三重缓冲 **OS 共享内存 RGBA 纹理环（`EPHRGBA1`）**（Windows `CreateFileMappingW` + Linux `shm`，`Acquire/Release` 无锁切槽，无订阅者时零帧拷贝） `[FEAT-UI-01]`
- [ ] **T1-11** `[Cross]` 实现 `ephemerisd` 主进程：多开并发 `SessionManager`（同设备互斥、多设备并发）、`daemon.ping/shutdown`、`device.discover`、`session.*`、`preview.subscribe/unsubscribe` 与全局紧急熔断广播 `[FEAT-CORE-01] [FEAT-CORE-02] [FEAT-CORE-06]`
- [ ] **T1-12** `[Cross]` 实现 `ephemeris-cli` 命令行工具（`status` / `devices` / `start` / `stop` / `panic-stop` / `assets rebuild`） `[FEAT-CORE-01]`

### 1.4 Flutter Desktop 原生控制台壳层与零编码 GPU 预览（`core-bridge` / `apps/windows-client`）
- [ ] **T1-13** `[Windows/CI]` 实现 `core-bridge`（`flutter_rust_bridge v2` 异步 IPC 客户端 + `FlutterDesktopTextureRegistrar` 映射共享内存 RGBA 纹理槽 + Windows 全局热键 `F12` 注册） `[FEAT-UI-01] [FEAT-CORE-06]`
- [ ] **T1-14** `[Windows/CI]` 搭建 Flutter Desktop Windows 客户端框架：自动拉起/热重连 `ephemerisd`、关闭窗口选择「最小化托盘 / 退出 GUI 后台驻留」、多账号设备档案管理页、多标签并发实时预览画布（含 ROI 框叠加） `[FEAT-CORE-01] [FEAT-CORE-03] [FEAT-UI-01]`
- [ ] **T1-15** `[Windows/CI]` **M1 实机验收**：在本地 Windows 机同时连接 MuMu 12、雷电 9 与 Android 手机验证低延迟实时预览、`16:9` 宽屏去蓝边标定、关闭 GUI 守护进程不中断及 `F12` 急停

---

## Milestone 2（`v0.2.0-alpha`）：国服特征管道与多账号双仓纯只读盘点

### 2.1 国服特征构建器与双通道热更新（`tools/fgo-cn-asset-builder`）
- [ ] **T2-01** `[Linux]` 实现 Atlas Academy `CN` 图鉴数据拉取与清洗（分类映射：`servant / craft_essence / exp / ce_exp`；自动标注 `obtain_source`、`burn_rare_prism`、友情池稀有从者及羁绊/情人节/纪念礼装硬保护标记） `[FEAT-FGO-01]`
- [ ] **T2-02** `[Linux]` 实现 **国服千里眼 EX 交叉比对器**：拉取 `JP` 未来 12 个月 `eventBonus` 数据映射回国服礼装 ID，生成 `clairvoyance_events` 保护清单 `[FEAT-FGO-01]`
- [ ] **T2-03** `[Linux]` 批量下载并裁剪中心 45% 卡面图标，提取 `64-bit dHash/pHash` + `128-d f16` 特征向量，打包输出标准 `.ephpack`（`zstd tar`：`pack_manifest.json` + `catalog.json` + `features.bin` + `templates/`） `[FEAT-FGO-01]`
- [ ] **T2-04** `[Cross]` 在 `ephemerisd` 实现双通道特征包更新器（支持 GitHub Releases / 镜像 CDN + HTTP/SOCKS5 代理下载校验 SHA-256，以及调用本地构建逻辑离线重建） `[FEAT-FGO-01]`

### 2.2 通用多账号 SQLite WAL 账本（`crates/core-ledger`）
- [ ] **T2-05** `[Linux]` 编写 SQLite Schema v1 迁移脚本（严格落地 `ledger-schema.md` 全部 9 张表、外键约束、索引与 `WAL / busy_timeout` 初始化） `[FEAT-LEDGER-01]`
- [ ] **T2-06** `[Linux]` 实现按 `account_profile_id` 隔离的并发读写仓储层、`.ephpack` `catalog.json` 导入器与 **双仓新鲜度前置锁**（必需容器缺失或超时则配额恒为 `0`），补齐多账号隔离单测 `[FEAT-LEDGER-01] [FEAT-SAFE-03]`

### 2.3 共享 ONNX 视觉引擎与 FGO 国服网格识别（`crates/core-vision`）
- [ ] **T2-07** `[Linux]` 实现进程内全局共享的线程安全 **ONNX Runtime 推理池**（`ort`）与有界并发队列，验证多开并发下内存零倍增 `[FEAT-VIS-01]`
- [ ] **T2-08** `[Linux]` 实现动态 5~8 列网格 Sobel 投影切分器（自动丢弃裁剪 `> 12%` 的半截行，归一化单卡至 `128×140`） `[FEAT-FGO-03]`
- [ ] **T2-09** `[Linux]` 实现中心 45% 两阶段检索器（`pHash` Top-16 粗筛 + `128-d` 余弦相似度精排），固化 **Fail-Closed 阈值**（`S1 < 0.995` 或 `S1 - S2 < 0.015` 强制输出 `__unknown__` + `is_locked = true`） `[FEAT-SAFE-02] [FEAT-FGO-03]`
- [ ] **T2-10** `[Linux]` 实现四角与底部独立 ROI 检测器：左上锁定 `🔒`（偏向安全阈值 `≥ 0.65`）、右下满破金星 `★`、右上装备 `E`、灰显/选中序号状态、底部轻量 ONNX 数字/短词 OCR（`Lv.` / `宝具Lv.1~5`） `[FEAT-FGO-03]`
- [ ] **T2-11** `[Linux]` 实现定距消惯性滚动去重器（末端 `150ms` 驻停 + 静止帧判定 + 尾行最长公共子序列对齐） `[FEAT-FGO-03]`

### 2.4 FGO 国服底座、只读盘点插件与图鉴看板
- [ ] **T2-12** `[Linux]` 实现 `plugins/game-fgo-cn`（先以 `EphemerisPlugin` Rust Trait 直挂）：国服 `1920×1080` 界面状态识别、菜单导航图、【宝具等级】视图切换器、B 站小电视悬浮球自动移位及通信重试/SDK 弹窗看门狗 `[FEAT-FGO-02]`
- [ ] **T2-13** `[Linux]` 实现 `plugins/fgo-inventory-scanner`：依次扫描【现行所持】与【灵基保管室】从者/礼装写入 `core-ledger`（纯只读零破坏点击） `[FEAT-FGO-03]`
- [ ] **T2-14** `[Windows/CI]` 在 Flutter 控制台实现 **资产图鉴看板**（`SliverGrid` 2000+ 卡片流畅滚动、双仓数量/锁定/宝具/满破展示、千里眼徽标、单卡白名单与 `N/M` 保留水位编辑） `[FEAT-UI-02]`
- [ ] **T2-15** `[Cross]` **M2 精度验收**：构建 `MockReplay` 真实国服截图回归集并在实机跑完整双仓只读盘点，验证卡牌 ID 与状态综合识别率 `≥ 99.9%`

---

## Milestone 3（`v0.5.0-beta`）：两级安全护栏、Cron 调度与 `.epkg` Wasm 沙箱

### 3.1 高阶待办队列、`Quota Token` 与滚动审计（`crates/core-ledger`）
- [ ] **T3-01** `[Linux]` 实现 `pending_high_tier_actions` 完整生命周期（双仓盘点自动入队、重新盘点令旧待办失效、用户 `APPROVE/REJECT` 接口） `[FEAT-UI-03]`
- [ ] **T3-02** `[Linux]` 实现 `Quota Token` 状态机（15 分钟 TTL、按 `(account_profile_id, session_id, asset_id)` 原子扣减 `consumed_qty`、归零硬件级拒点与批量 `REVOKE`） `[FEAT-SAFE-05]`
- [ ] **T3-03** `[Linux]` 实现 `audit_logs` 写入与 **500 条滚动清理器**（同步删除过期记录及其磁盘确认框高清截图） `[FEAT-SAFE-07]`

### 3.2 引擎层五道物理防越界护栏（`crates/core-engine`）
- [ ] **T3-04** `[Linux]` 实现 **Drag-to-Tap Fallback 拖拽路径几何安检器**：展开拖拽折线覆盖全部卡槽，一旦途径任意未锁高星/保护卡/未知卡即强制禁用拖拽、降级逐张单点并记录 `DRAG_FALLBACK_TO_TAP` `[FEAT-SAFE-04]`
- [ ] **T3-05** `[Linux]` 实现 **Two-Stage Commit 确认框 1:1 缩略图独立复核器**：扫描确认弹窗全部缩略图与本轮核销清单做集合全等比对（`Expected == Actual`），任何偏差立即触发 `Panic Stop`、撤销令牌并保存现场截图 `[FEAT-SAFE-06]`
- [ ] **T3-06** `[Linux]` 编写 **`MockReplay` 安全对抗测试套件**（模拟低星中间混入未锁 4★ 卡验证拖拽降级、模拟确认框替换 1 张缩略图验证 `Panic Stop`、模拟未扫保管室验证配额恒为 0、模拟置信度 `0.994` 验证跳过） `[FEAT-HAL-05] [FEAT-SAFE-01..06]`

### 3.3 Cron 定时调度与通知推送（`crates/ephemerisd`）
- [ ] **T3-07** `[Linux]` 集成轻量 Cron 定时调度引擎（读写 `cron_schedules` 表，支持时区 `Asia/Shanghai`，按账号档案自动拉起非冲突会话） `[FEAT-CORE-04]`
- [ ] **T3-08** `[Cross]` 实现通知模块：Windows Toast 原生通知 + 通用 Webhook 客户端（Bark / 飞书 / 企业微信 / Telegram 模板与重试） `[FEAT-CORE-05]`

### 3.4 `.epkg` Wasmtime 沙箱、签名校验与 Flutter 审阅/表单台（`crates/core-plugin-host` / Flutter）
- [ ] **T3-09** `[Linux]` 实现 `.epkg` ZIP 确定性打包与解包加载器、`manifest.toml` 解析、**Ed25519 数字签名校验器**及「开发者模式」未签名加载开关 `[FEAT-PLUG-01] [FEAT-PLUG-02]`
- [ ] **T3-10** `[Linux]` 实现 `wasmtime` 插件沙箱运行时（内存硬上限 + Fuel 预算防死循环 + `Pipeline JSON` 执行器 + `ephemeris:vision / ledger / guarded_hal` 受控 Host Imports），将官方插件验证编译为 `.epkg` `[FEAT-PLUG-01]`
- [ ] **T3-11** `[Windows/CI]` 在 Flutter 控制台实现三大进阶界面：
  - **高阶待办集中审阅台**（高亮展示待确认项、双仓依据预览与二次确认按钮） `[FEAT-UI-03]`
  - **JSON Schema 动态插件配置表单引擎**（含 `asset_whitelist_picker` 原生图鉴选择器） `[FEAT-UI-04]`
  - **审计日志与现场确认截图回放台** + 定时巡检任务配置页 `[FEAT-UI-05] [FEAT-CORE-04]`

---

## Milestone 4（`v1.0.0`）：FGO 国服初版全功能闭环与正式交付

### 4.1 从者管理与低星搓丸子插件（`plugins/fgo-card-enhancer`）
- [ ] **T4-01** `[Linux]` 实现 FGO 经验表与 **从者防溢出精准喂种火精算器**（计算同职阶 `1.2x` 加成、动态适配大成功/极大成功跳级）+ **普通素材自动灵基再临** `[FEAT-FGO-04] [FEAT-FGO-05]`
- [ ] **T4-02** `[Linux]` 实现 **`1★~3★` 常规从者自动升宝（NP5）**（跳过友情池稀有从者） `[FEAT-FGO-06]`
- [ ] **T4-03** `[Linux]` 实现 **低星礼装自动搓小丸子（`Lv.50/55` CE Bomb）流水线**：选定 `1★/2★` 底卡 ➔ 第一时间自动上锁 ➔ 同名满破 ➔ 安全条件长按拖拽喂入未锁 `1★~2★` 礼装与礼装经验卡 ➔ 搓满保持锁定入库切换下一颗 `[FEAT-FGO-09]`
- [ ] **T4-04** `[Linux]` 实现 **`3★` 普通礼装自动满破与去向分流**（喂丸子 vs 卖绿方开关，遵循千里眼保护） `[FEAT-FGO-10]`
- [ ] **T4-05** `[Linux]` 实现二级高阶确认强化动作：**`4★/5★` 从者宝具强化**、**`4★/5★` 礼装同名满破** 与 **高阶稀缺素材（圣杯/结晶/金芙芙）显式单次执行**（全部经看板二次确认 + `Quota Token` + 确认框 1:1 复核） `[FEAT-FGO-07] [FEAT-FGO-08] [FEAT-FGO-11]`

### 4.2 按卡分级安全变还插件（`plugins/fgo-card-seller`）
- [ ] **T4-06** `[Linux]` 实现一级全自动变还：铜银种火（硬保护礼装经验卡与默认保留金种火）、双仓已满宝 `1★~3★` 常规溢出从者（硬保护友情池稀有从者）、配置为卖绿方的非千里眼 `3★` 普通礼装 `[FEAT-FGO-12]`
- [ ] **T4-07** `[Linux]` 实现二级高阶确认变还规划与执行：
  - `4★/5★` 满宝卡池溢出从者（校验双仓锁定 `NP5` + 扣除复制人数 `M` + 自动剔除 0 金方活动赠送/巡灵 4★ 从者） `[FEAT-FGO-13]`
  - `4★` 溢出礼装（校验双仓锁定满破水位 `N` + 剔除羁绊/情人节/纪念/千里眼未来 1 年加成礼装） `[FEAT-FGO-14]`
  - `5★` 礼装（默认全局只读保护，仅放行单卡白名单 + 满破水位 + 用户二次确认） `[FEAT-FGO-14]`

### 4.3 实机压测、打包与 `v1.0.0` 发布
- [ ] **T4-08** `[Windows/CI]` 全量 **Dry-Run 模式**（停在最终确认框不点确定）与真实账号小批量实机验证：覆盖 MuMu 12 最小化挂机、雷电 9 置后挂机、Android `20:9/21:9` 手机直连长按折线拖拽及多开并发场景
- [ ] **T4-09** `[Cross]` 完善用户手册、插件开发者指南（`ephemeris-plugin-sdk` 示例插件模板）与 Windows 安装包发布，打上 **`v1.0.0`** 正式版标签

---

## Post-V1 / V2 远期扩展待办（暂不阻塞 V1）

- [ ] **T5-01** `[V2]` FGO 扩展插件：`fgo-present-box`（礼物箱条件领取）与 `fgo-fp-gacha`（友情池连续抽卡 ➔ 满仓自动搓丸子/卖卡流水线） `[FEAT-V2-01]`
- [ ] **T5-02** `[V2]` FGO 扩展插件：无限池自动抽箱与周回战斗辅助 `[FEAT-V2-02]`
- [ ] **T5-03** `[V2]` 接入第二款长线手游底座与日常维护 `.epkg` 插件族（验证多游戏并发日常维护生态闭环） `[FEAT-V2-03]`
