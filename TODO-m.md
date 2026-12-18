# Ephemeris（星历）已完成任务归档（TODO-m / Completed Tasks）

- **说明**：本文档归档已从 [TODO.md](TODO.md) 完成并验证通过的研发任务（截至 `v1.0.0-rc.35`，全工作区 **21 个 crate** 全部单元 / 对抗 / 并发压测通过，`cargo clippy --workspace --all-targets -- -D warnings` 零警告，Flutter Desktop 15 个 Dart 文件校验通过，Linux Core & Windows x64 CI 全绿）。
- **最近更新**：`2026-12-18`

---

## Phase 0：开发环境、Workspace 脚手架与 CI 基础设施（全部完成）

- [x] **T0-01** `[Linux]` 安装当前 Rocky Linux 10.3 开发工具链：`gcc`、`pkg-config`、`sqlite-devel`、`openssl-devel`、`rustup`（`stable 1.100.1` + `clippy` + `rustfmt` + `wasm32-unknown-unknown` 目标）
- [x] **T0-02** `[Cross]` 写入开源双协议文件：根目录 [LICENSE](LICENSE)（`AGPL-3.0`）以及 [crates/ephemeris-plugin-sdk/LICENSE-MIT](crates/ephemeris-plugin-sdk/LICENSE-MIT) + [crates/ephemeris-plugin-sdk/LICENSE-APACHE](crates/ephemeris-plugin-sdk/LICENSE-APACHE)
- [x] **T0-03** `[Cross]` 初始化根 [Cargo.toml](Cargo.toml) Workspace 与 16 个 crate 骨架（含 `examples/sample-plugin`）
- [x] **T0-04** `[Cross]` 搭建 GitHub Actions 工作流：[ci-linux-core.yml](.github/workflows/ci-linux-core.yml)、[ci-windows-build.yml](.github/workflows/ci-windows-build.yml)、[asset-fgo-cn-daily.yml](.github/workflows/asset-fgo-cn-daily.yml)

---

## Milestone 1（`v0.1.0-alpha`）：守护进程底座、四通道 HAL 与控制台壳层（代码全部完成）

- [x] **T1-01** `[Linux]` 定义跨平台通用基础类型：`LogicalPoint(1920×1080)`、`LogicalRect`、`ViewportTransform`、`SessionId`、`AccountProfileId`、`AssetRecord`、`PluginManifest`（[types.rs](crates/ephemeris-plugin-sdk/src/types.rs)） `[FEAT-PLUG-01]`
- [x] **T1-02** `[Linux]` 定义 `EphemerisPlugin` Trait、`HostReadContext` 与 `HostGuardedContext`（物理不暴露 `unlock_asset` / `raw_unverified_confirm_tap` / `fs_open` / `net_connect`，[plugin.rs](crates/ephemeris-plugin-sdk/src/plugin.rs)） `[FEAT-PLUG-01] [FEAT-SAFE-01]`
- [x] **T1-03** `[Linux]` 定义统一异步 `DeviceDriver` Trait 与多实例发现接口 `DeviceEnumerator` / `CompositeEnumerator`（[driver.rs](crates/core-hal/src/driver.rs)） `[FEAT-CORE-02]`
- [x] **T1-04** `[Linux]` 实现 `16:9` 视口自动标定器（支持 `16:9`、`20:9`、`21:9`、`4:3` 自动裁剪、`±4px` 边缘微调、双线性归一化及双向坐标映射，[viewport.rs](crates/core-hal/src/viewport.rs)） `[FEAT-HAL-04]`
- [x] **T1-05** `[Linux]` 实现 **`Driver::MockReplay`**（PNG/RGBA 序列与 `scenario.toml` 回放、全量输入轨迹录制与确定性契约断言，[mock_replay.rs](crates/core-hal/src/mock_replay.rs)） `[FEAT-HAL-05]`
- [x] **T1-06** `[Windows/CI]` 实现 **`Driver::MuMu12`**（`external_renderer_ipc.dll` / `nemu_ipc` Windows FFI 动态加载、共享内存抓帧、后台连续触控及 `MuMuManager.exe info -v all` 实例发现解析，[mumu12.rs](crates/core-hal/src/mumu12.rs)） `[FEAT-HAL-01]`
- [x] **T1-07** `[Windows/CI]` 实现 **`Driver::LDPlayer9`**（`ldconsole list2` 解析器、Win32 `PostMessageW` 后台触控流及 `IsIconic` 最小化冻结检测提醒，[ldplayer9.rs](crates/core-hal/src/ldplayer9.rs)） `[FEAT-HAL-02]`
- [x] **T1-08** `[Windows/CI]` 实现 **`Driver::AndroidDirect`**（USB / 无线 `adb devices -l` 解析、免安装推送 `scrcpy-server` 至 `/data/local/tmp`、TCP 控制通道与 Scrcpy v2 `INJECT_TOUCH_EVENT` 连续长按折线拖拽封包，[android_direct.rs](crates/core-hal/src/android_direct.rs)） `[FEAT-HAL-03]`
- [x] **T1-09** `[Cross]` 实现 `core-ipc` 长度前缀 JSON-RPC 2.0 通信层（Windows Named Pipe + Linux UDS `0600` 权限，[protocol.rs](crates/core-ipc/src/protocol.rs) / [transport.rs](crates/core-ipc/src/transport.rs)） `[FEAT-CORE-01]`
- [x] **T1-10** `[Cross]` 实现三重缓冲 **OS 共享内存 RGBA 纹理环（`EPHRGBA1`）**（64 字节对齐、`Acquire/Release` 无锁切槽、无订阅者零帧拷贝，[shm_ring.rs](crates/core-ipc/src/shm_ring.rs)） `[FEAT-UI-01]`
- [x] **T1-11** `[Cross]` 实现 `ephemerisd` 主进程：多开并发 `SessionManager`（同设备互斥、多设备并发）、全部 16 项 Control Plane RPC 与全局 `event.panic_stop` 广播（[session.rs](crates/ephemerisd/src/session.rs) / [server.rs](crates/ephemerisd/src/server.rs)） `[FEAT-CORE-01] [FEAT-CORE-02] [FEAT-CORE-06]`
- [x] **T1-12** `[Cross]` 实现 `ephemeris-cli` 命令行工具（`status` / `devices` / `start` / `stop` / `panic-stop` / `assets rebuild`，[main.rs](crates/ephemeris-cli/src/main.rs)） `[FEAT-CORE-01]`
- [x] **T1-13** `[Windows/CI]` 实现 `core-bridge`（自动拉起/分离 `ephemerisd` 异步 IPC 桥接、`EPHRGBA1` 共享内存零拷贝纹理描述符与 Windows 全局 `F12` 热键监听，[lib.rs](crates/core-bridge/src/lib.rs)） `[FEAT-UI-01] [FEAT-CORE-06]`
- [x] **T1-14** `[Windows/CI]` 搭建 Flutter Desktop Windows 客户端框架：退出窗口「最小化托盘 / 退出 GUI 后台驻留」选择、多标签并发实时预览画布（含 ROI 调试框 `CustomPainter`）、`DEV UNSIGNED PLUGIN` 状态徽标（[main.dart](apps/windows-client/lib/main.dart) / [dashboard_page.dart](apps/windows-client/lib/pages/dashboard_page.dart)） `[FEAT-CORE-01] [FEAT-CORE-03] [FEAT-UI-01]`

---

## Milestone 2（`v0.2.0-alpha`）：国服特征管道、SQLite WAL 账本与双仓只读盘点（代码全部完成）

- [x] **T2-01** `[Linux]` 实现 Atlas Academy `CN` 图鉴数据拉取与清洗（`servant / craft_essence / exp / ce_exp`、`obtain_source`、`burn_rare_prism`、友情池稀有从者及羁绊/情人节/纪念礼装硬保护，[atlas.rs](tools/fgo-cn-asset-builder/src/atlas.rs)） `[FEAT-FGO-01]`
- [x] **T2-02** `[Linux]` 实现 **国服千里眼 EX 交叉比对器**：拉取 `JP` 未来 12 个月 `eventBonus` 数据映射回国服礼装 ID 生成 `clairvoyance_events` 保护清单（[clairvoyance.rs](tools/fgo-cn-asset-builder/src/clairvoyance.rs)） `[FEAT-FGO-01]`
- [x] **T2-03** `[Linux]` 批量裁剪中心 45% 图标提取 `64-bit dHash` + `128-d f16` 向量，打包输出带 SHA-256 清单的 `.ephpack`（`zstd tar`，[pack.rs](tools/fgo-cn-asset-builder/src/pack.rs)） `[FEAT-FGO-01]`
- [x] **T2-04** `[Cross]` 在 `ephemerisd` 实现双通道特征包更新器（CDN + HTTP/SOCKS5 代理下载校验 SHA-256 + 本地构建兜底，[assets_updater.rs](crates/ephemerisd/src/assets_updater.rs)） `[FEAT-FGO-01]`
- [x] **T2-05** `[Linux]` 编写 SQLite Schema v1 迁移脚本（完整落地 `ledger-schema.md` 全部 9 张表、外键、索引与 `WAL / busy_timeout`，[001_initial_schema.sql](crates/core-ledger/migrations/001_initial_schema.sql)） `[FEAT-LEDGER-01]`
- [x] **T2-06** `[Linux]` 实现按 `account_profile_id` 隔离的并发读写仓储、`catalog.json` 导入器与 **双仓新鲜度前置锁**（必需容器缺失或超时配额恒为 `0`，[store.rs](crates/core-ledger/src/store.rs)） `[FEAT-LEDGER-01] [FEAT-SAFE-03]`
- [x] **T2-07** `[Linux]` 实现进程内全局共享线程安全推理池（`SharedInferencePool`）与有界并发信号量，验证多开并发零内存倍增（[pool.rs](crates/core-vision/src/pool.rs)） `[FEAT-VIS-01]`
- [x] **T2-08** `[Linux]` 实现动态 5~8 列网格 Sobel 投影切分器（自动丢弃裁剪 `> 12%` 半截行并归一化至 `128×140`，[grid.rs](crates/core-vision/src/grid.rs)） `[FEAT-FGO-03]`
- [x] **T2-09** `[Linux]` 实现中心 45% 两阶段检索器（`pHash` Top-16 粗筛 + `128-d` 余弦相似度精排），固化 Fail-Closed 阈值（`S1 < 0.995` 或 `S1 - S2 < 0.015` 强制 `__unknown__` + `is_locked = true`，[features.rs](crates/core-vision/src/features.rs)） `[FEAT-SAFE-02] [FEAT-FGO-03]`
- [x] **T2-10** `[Linux]` 实现四角与底部独立 ROI 检测器（锁定偏向安全 `≥ 0.65`、满破金星 `★`、装备 `E`、灰显/选中态及底部 OCR 解析，[roi.rs](crates/core-vision/src/roi.rs)） `[FEAT-FGO-03]`
- [x] **T2-11** `[Linux]` 实现定距消惯性滚动去重器（`150ms` 驻停参数、`< 0.1%` 静止帧判定、尾行 LCS 对齐与触底检测，[scroll.rs](crates/core-vision/src/scroll.rs)） `[FEAT-FGO-03]`
- [x] **T2-12** `[Linux]` 实现 `plugins/game-fgo-cn`：简中 `1920×1080` 界面锚点与分类、最短路径导航图、B 站悬浮球自动移位、网络重试退避及 SDK 弹窗看门狗（[lib.rs](plugins/game-fgo-cn/src/lib.rs)） `[FEAT-FGO-02]`
- [x] **T2-13** `[Linux]` 实现 `plugins/fgo-inventory-scanner`：依次只读扫描【现行所持】与【灵基保管室】从者/礼装并输出 Fail-Closed 账本记录（[lib.rs](plugins/fgo-inventory-scanner/src/lib.rs)） `[FEAT-FGO-03]`
- [x] **T2-14** `[Windows/CI]` 在 Flutter 控制台实现 **资产图鉴看板**（`SliverGrid` 2000+ 卡片流畅滚动、双仓数量/锁定/宝具/满破、千里眼徽标与 5★ 白名单切换，[asset_gallery_page.dart](apps/windows-client/lib/pages/asset_gallery_page.dart)） `[FEAT-UI-02]`

---

## Milestone 3（`v0.5.0-beta`）：两级安全护栏、Cron 调度与 `.epkg` Wasm 沙箱（全部完成）

- [x] **T3-01** `[Linux]` 实现 `pending_high_tier_actions` 完整生命周期（自动入队、重扫令旧待办自动 `EXPIRED`、用户 `APPROVE/REJECT`，[store.rs](crates/core-ledger/src/store.rs)） `[FEAT-UI-03]`
- [x] **T3-02** `[Linux]` 实现 `Quota Token` 状态机（15 分钟 TTL、按 `(account_profile_id, session_id, asset_id)` 原子扣减、归零硬件级拒点与批量 `REVOKE`，[store.rs](crates/core-ledger/src/store.rs)） `[FEAT-SAFE-05]`
- [x] **T3-03** `[Linux]` 实现 `audit_logs` 写入与 **500 条滚动清理器**（同步安全删除过期记录及磁盘截图，[store.rs](crates/core-ledger/src/store.rs)） `[FEAT-SAFE-07]`
- [x] **T3-04** `[Linux]` 实现 **Drag-to-Tap Fallback 拖拽路径几何安检器**（[drag_guard.rs](crates/core-engine/src/drag_guard.rs)） `[FEAT-SAFE-04]`
- [x] **T3-05** `[Linux]` 实现 **Two-Stage Commit 确认框 1:1 缩略图独立复核器**（[commit_guard.rs](crates/core-engine/src/commit_guard.rs) / [executor.rs](crates/core-engine/src/executor.rs)） `[FEAT-SAFE-06]`
- [x] **T3-06** `[Linux]` 编写并通过 **`MockReplay` 安全对抗测试套件**（未锁 4★ 混入拖拽降级、确认框替换缩略图 `Panic Stop` + 令牌撤销 + 截图落盘 + 绝不点确定、缺保管室配额恒为 0、置信度 `0.994` 跳过，[security_adversarial.rs](crates/core-engine/tests/security_adversarial.rs)） `[FEAT-HAL-05] [FEAT-SAFE-01..06]`
- [x] **T3-07** `[Linux]` 集成轻量 5 位 Cron 定时调度引擎（支持 `Asia/Shanghai` 与任意 IANA 时区，接入 `cron.upsert/cron.list`，[cron.rs](crates/ephemerisd/src/cron.rs)） `[FEAT-CORE-04]`
- [x] **T3-08** `[Cross]` 实现通知模块：Windows Toast 原生通知 + Bark / 飞书 / 企业微信 / Telegram Webhook 格式化与指数退避重试（[notify.rs](crates/ephemerisd/src/notify.rs)） `[FEAT-CORE-05]`
- [x] **T3-09** `[Linux]` 实现 `.epkg` 确定性 ZIP 打包解包、`manifest.toml` 解析、**Ed25519 数字签名校验**与开发者模式未签名加载开关（[epkg.rs](crates/core-plugin-host/src/epkg.rs)） `[FEAT-PLUG-01] [FEAT-PLUG-02]`
- [x] **T3-10** `[Linux]` 实现 `wasmtime` 插件沙箱运行时（线性内存硬上限 + Fuel 预算防死循环陷阱 + `Pipeline JSON` 执行器 + `ephemeris_vision/ledger/guarded_hal` 受控 Host Imports），并验证全部官方插件编译至 `wasm32-unknown-unknown`（[sandbox.rs](crates/core-plugin-host/src/sandbox.rs)） `[FEAT-PLUG-01]`
- [x] **T3-11** `[Windows/CI]` 在 Flutter 控制台实现高阶待办审阅台（[high_tier_review_page.dart](apps/windows-client/lib/pages/high_tier_review_page.dart)）、JSON Schema 动态插件配置表单含 `asset_whitelist_picker`（[schema_form_page.dart](apps/windows-client/lib/pages/schema_form_page.dart)）、审计日志截图回放与 Cron 配置页（[audit_and_cron_page.dart](apps/windows-client/lib/pages/audit_and_cron_page.dart)） `[FEAT-UI-03] [FEAT-UI-04] [FEAT-UI-05]`

---

## Milestone 4（`v1.0.0`）：FGO 国服初版全功能与文档（代码与文档完成）

- [x] **T4-01** `[Linux]` 实现 FGO 经验表与 **从者防溢出精准喂种火精算器**（同职阶 `1.2x`、大成功/极大成功防溢出分段）+ **普通素材自动灵基再临判定**（[exp_calc.rs](plugins/fgo-card-enhancer/src/exp_calc.rs)） `[FEAT-FGO-04] [FEAT-FGO-05]`
- [x] **T4-02** `[Linux]` 实现 **`1★~3★` 常规从者自动升宝（NP5）**（硬跳过友情池稀有从者，[lib.rs](plugins/fgo-card-enhancer/src/lib.rs)） `[FEAT-FGO-06]`
- [x] **T4-03** `[Linux]` 实现 **低星礼装自动搓小丸子（`Lv.50/55` CE Bomb）流水线**（选底卡 ➔ 第一时间上锁 ➔ 同名满破 ➔ 安全喂狗粮/礼装经验卡 ➔ 搓满保持锁定入库，[ce_bomb.rs](plugins/fgo-card-enhancer/src/ce_bomb.rs)） `[FEAT-FGO-09]`
- [x] **T4-04** `[Linux]` 实现 **`3★` 普通礼装自动满破与去向分流**（喂丸子 vs 卖绿方 vs 保留，遵循千里眼保护，[ce_bomb.rs](plugins/fgo-card-enhancer/src/ce_bomb.rs)） `[FEAT-FGO-10]`
- [x] **T4-05** `[Linux]` 实现二级高阶确认强化规划与执行（`4★/5★` 升宝、礼装满破、稀缺高阶素材，仅提交待办队列 + 强校验 `Quota Token` + 确认框 1:1 复核，[lib.rs](plugins/fgo-card-enhancer/src/lib.rs)） `[FEAT-FGO-07] [FEAT-FGO-08] [FEAT-FGO-11]`
- [x] **T4-06** `[Linux]` 实现一级全自动变还（铜银种火且硬保护礼装经验卡与默认保留金种火、双仓满宝 `1★~3★` 溢出从者且硬保护友情池稀有从者、非千里眼 `3★` 普通礼装，[lib.rs](plugins/fgo-card-seller/src/lib.rs)） `[FEAT-FGO-12]`
- [x] **T4-07** `[Linux]` 实现二级高阶确认变还规划与执行（`4★/5★` 满宝卡池溢出扣减 `M` 且自动剔除 `0` 金方活动赠送从者、`4★` 溢出礼装校验满破水位 `N` 且剔除羁绊/情人节/纪念/千里眼礼装、`5★` 礼装默认全局只读保护仅放行白名单，[lib.rs](plugins/fgo-card-seller/src/lib.rs)） `[FEAT-FGO-13] [FEAT-FGO-14]`
- [x] **T4-09** `[Cross]` 完成用户手册（[user-guide.md](docs/user-guide.md)）、插件开发者指南（[plugin-dev-guide.md](docs/plugin-dev-guide.md)）、社区插件模板（[examples/sample-plugin](examples/sample-plugin/src/lib.rs)）与 [CHANGELOG.md](CHANGELOG.md) 更新（Windows 安装包构建流水线已就绪）


## 锁定态自动比对（`inventory.lock_audit` / `ephemeris-cli lock-audit`）（2026-12-17 完成）

- 目标：用游戏「灵基变还」页做锁定态的独立真值，和账本 `is_locked` 核对。只读：只拖动列表，绝不点卡 / `决定` / `统一锁定` / `统一标记`，不写账本。
- 实现：`crates/core-vision/src/return_shop.rs`（5 列页面落位、相邻帧纵向位移测量、页签识别、挂锁探针）、`crates/ephemerisd/src/lock_audit.rs`（审计循环与比对）、RPC `inventory.lock_audit`、CLI `lock-audit`（`craft_essence` / `command_code`）。
- 实机结论（rc.31，`dd408bf`，CI 产物，独立端点 + 账本拷贝）：
  - 概念礼装：36 步 106 秒，页面未锁 255 = 账本未锁 255，逐 `asset_id` 差异 0，未识别 0，排序一致，走到锁定区，结论「一致」。这是游戏自身的独立真值，证实 rc.26 的锁定判定对礼装正确。
  - 指令纹章：1 步 4 秒，页面未锁 7 = 账本未锁 7；6 张识别且与账本一致；1 张页面上的卡未通过识别门槛（账本侧 `cc:8400030`），结论为「不确定」而非「一致」。
  - 整页清点（离线 Python，98 步）：礼装 846 张，带锁 591 / 未锁 255，与账本总数一致；页头标称 841 与实数 846 差 5，原因未明（与账本无关）。
  - 该页把未锁卡排在最前；带挂锁卡无需识别。
- 限制：仅礼装 / 纹章；保管室礼装与从者未覆盖；桌面客户端没有入口。
- 迭代记录（同一功能的修复都记于此）：
  - rc.28 `4893ceb`：首版；CI 两次因 clippy `chunks_exact_to_as_chunks` 失败（`227aa27`、`f943fe7` 修）。
  - rc.29 `11e1aad`：实机暴露三缺陷——停止条件（分界落在行中间永不停）、末行空槽误计、页首拖动没动当到底。CI（`11e1aad` 的 rc.29 最终版）：Linux Core 49964513322 / Windows 49964513353 success。
  - rc.30 `b45a4a7`：按页签几何（错误）+ 页首确认 + 最后一小段位移并入。
  - rc.31 `dd408bf`：撤回按页签几何（纹章与礼装同网格：卡顶 284、行距 300；239 是列表容器上沿）。
  - rc.31 CI：Linux Core 49969438202 / Windows 49969438199 success。
- 未清理：`~/.ephemeris/_shop_dbg*`、桌面 `ephemeris-ci-rc28-test`（CI 包、账本拷贝、截图）——删除需用户确认。
- rc.32 `c0bb3ad`（纹章 1 张未识别卡）：
  - 根因：审计 `identify()` 只按固定布局裁一次；仓库扫描在首次 unknown 后会按 12 个微位移偏移重试。`cc:8400030`（纹章：死尸）固定布局 r1=0.9195 / margin=0.093（r2=`cc:8400050` 光轮），三套门限都不过；`(+3,0)` 偏移 r1=0.9336 / margin=0.162 通过。
  - 修复：偏移表抽成共享常量 `live_runner::MICRO_SHIFT_RETRY_OFFSETS`，审计重试复用同一组偏移与同一门限（0.995 / 0.015 与范围门限均未放宽，`FEAT-SAFE-02` 不变）。新增 2 个单测。
  - CI：Linux Core 49989842400 / Windows 49989842382 success。
  - 实机复测（CI 产物 `ephemeris-v1.0.0-rc.32-windows-x64.zip`，sha256 校验通过，独立端点 + 账本拷贝，全程只读，`已选中 0/999` 始终不变）：
    - 指令纹章：1 步 5.4 秒，页面未锁 7 = 账本未锁 7，未识别 0，差异 0，排序一致，走到锁定区，`matches=true`。
    - 概念礼装回归：36 步 62.8 秒，页面未锁 255 = 账本未锁 255，未识别 0，差异 0，`matches=true`。
  - 复测中发现的环境事实：模拟器里游戏任务可能跑在副屏（display 2/11）而 adb `screencap`/HAL 默认读主屏 0，此时截图是安卓桌面、审计按设计中止（「离开了灵基变还页面」）。用 `am display move-stack <taskId> 0` 把游戏任务移回主屏即恢复。
- **后续增强（rc.34–rc.35）**：
  - [x] **rc.34（`09df749`）桌面端 UI 接入与 `auto_lock` 护栏同步升级**：Flutter「资产图鉴 → 锁定态比对」页签落地（只读提示、汇总绿标/差异告警、逐 `asset_id` 差值列表）；`ephemerisd::auto_lock` 同步切换至 `rc.26/rc.32` 实机验证的外侧挂锁探针 `detect_card_padlock`（与内角评分 `< 0.35`、遮罩检查形成三重零解锁防线）。
  - [x] **rc.35（`fc507af`）从者页签口径落地**：`inventory.lock_audit` 支持 `asset_category = "servant"`，自动识别并跳过 `exp:*` / `fou:*` 强化素材卡（累计至 `shop_skipped_materials`），与账本仅含从者的快照口径对齐；CLI 与 Flutter UI 同步接入。

---

## Milestone 4.5（`v1.0.0-rc.18` – `v1.0.0-rc.26`）：实机反馈修复与 V1 全功能闭环（2026-12-15 – 2026-12-16 完成）

### A. 任意页面导航、筛选动作、空列表、纹章识别与挂锁修复（`rc.20–rc.26`）

- [x] **公告页弹层与任意页面自动导航（`rc.20 / rc.21 / rc.25`）**：
  - 根因取证（rc.19–rc.24）：① 游戏公告右上 `X` 曾被误判为 `SubPageWithBackButton`；② 主界面左上「通知」胶囊几何与返回键相同，而旧 `has_bottom_right_menu` 下方亮度探针在主界面恒为 `177.2 > 175` 导致主界面反复点「通知」形成 `Modal ↔ SubPage` 循环；③ `MenuDockOpen` 嵌在 `if has_bottom_right_menu` 内导致展开底栏永远检不出。
  - 修复：`core-vision::roi` 新增 `ModalWithTopRightClose`（关闭预算 8 次、步数 24、导航失败 `NotReached` 时 fail-closed 中止且绝不写账本）；去掉主界面下方亮度探针改查胶囊内深色文字像素（`≥ 400`）；新增独立 `MenuDockOpen` 检测（`y 770..930` 白色菱格 ≥ 5 块且含 `x≈457`「编队」）。
  - 实机复验（rc.25，`7da31b9`，2026-12-16）：从公告页启动 11 步自动到位并完成全 5 阶段盘点（`items` 357 / 846 / 247 / 0 / 280，`__unknown__` 仅 1）。
- [x] **灵基一览 & 灵基保管室「仅从者」筛选（`rc.20 / rc.21 / rc.22`）**：
  - 根因取证：保管室筛选弹窗打开在列表顶（`thumb≈205`），直接拖滑块只能落到两端并有 ~17px 回弹，跨过位于中部的「种类」行（`thumb≈376–392`）。
  - 修复：`find_filter_kind_row_y` 增加下方双按钮行判别；滚动改为「弹窗内容区每轮 250px 拖动 + 每轮重定位，最多 12 轮」，失败自动存 `~/.ephemeris/filter_debug/` 并 fail-closed 取消中止。
  - 实机复验（rc.22 `bec24ec` / rc.23 `1203c38`）：灵基一览 0 轮命中、保管室第 9 轮（rc.23 为 0 轮）命中并勾选校验通过。
- [x] **空筛选列表误切格与卡框存在性护栏（`rc.23` + 2026-12-16 安全补齐）**：
  - 根因取证：保管室筛选后 0 从者显示「没有符合设定条件的对象。」，旧版切 `7x3` 写入 36 条垃圾行（脏快照 `01a27a61-4508-706d-b13a-1652160bdea7` 已先经 SQLite backup API 备份至 `~/.ephemeris/backup-before-delete-20261216-001616.db` 后清除）。
  - 修复：新增 `core-vision::is_empty_list_notice`（rc.23 实机复验 `pages=0 items=0 unknown=0` 零垃圾行）与 `check_card_frame_presence`（特征检索前拦截空背景/渐变光晕/空槽）及 `detect_unified_lock_mode_active`、`WRITE_MODE_MAX_UNLOCKED_LOCK_SCORE = 0.35`。
- [x] **指令纹章透明通道与末页空格修复（`rc.24`，`cb0b887` / `1bb3103`）**：
  - 根因取证：Atlas 纹章 PNG 含 25%–58% 透明像素，旧构建器按黑底提取特征而游戏内为蓝灰卡底 RGB `(83,113,138)`；末页空格标准差 20.5–34.9 超出旧阈值 20。
  - 修复：`build_ephpack` 对 `cc:` 先执行 `flatten_alpha_over([83,113,138])`；`is_empty_fgo_grid_slot` 的 `max_std` 阈值 20→40（实卡最低 43.8）。离线 50 页 540 格复验恢复 22/23 未知格且原 517 命中零变化；rc.25 实机全仓 `__unknown__` 降至 1。
- [x] **外侧挂锁探针修复银框低星卡误判已锁（`rc.26`，`2ff9d00`）**：
  - 根因取证：旧 `detect_left_edge_padlock` 采样卡框内侧命中 ≤3★ 银白色边框导致大量未锁卡误判已锁。
  - 修复：新增 `detect_card_padlock` 仅采样卡框外侧条带（有锁 0.38–0.46 / 无锁 0.000，阈值 0.20）；离线 194 格纠正全部 36 处误锁、零反向误判，并经 rc.32 灵基变还独立真值 100% 证实。

### B. 阶段二衍生特性与 V1 全功能闭环（2026-12-16 完成）

- [x] **`FEAT-FGO-15` 重复数量统计（只读）**：`core-ledger::compute_duplicate_stats` + `ledger.duplicate_stats` RPC + UTF-8 BOM CSV/JSON 导出 + `ephemeris-cli duplicates` + Flutter「资产图鉴 → 重复统计 & 加锁」对账看板（含持有/锁定/未锁/需保留/可加锁/可售出/异常 `持有<保留且0锁定`）。
- [x] **`FEAT-FGO-16` 按需安全加锁（只加锁绝不解锁）**：`ephemerisd::auto_lock`（5 层 Fail-Closed 护栏：卡框存在 + 外侧挂锁探针 & 内角 `< 0.35` 只锁不解 + `0.995/0.015` 写门禁 + 配额扣减 + 默认 Dry-Run 与前后截图/SQLite 审计留证）+ `inventory.auto_lock` RPC + `ephemeris-cli auto-lock` + Flutter 触发入口。
- [x] **`FEAT-CORE-07` 自动化任务脚本引擎与内置编辑器**：规格 [automation-script-spec.md](docs/specs/automation-script-spec.md) + `core-engine::script`（`ephemeris.script.v1` 静态安全校验 + 内置 FGO/MM 脚本模板）+ `ephemerisd::script_runner` + `script.*` RPC + `ephemeris-cli script` + Flutter 可视化步骤 / JSON 双向编辑器。
- [x] **`FEAT-CORE-03` 多账号与设备档案隔离**：`account.{list,upsert,delete}` RPC + `ephemeris-cli account` + Flutter 顶部栏账号切换与档案管理弹窗。
- [x] **`FEAT-CORE-04` 后台 Cron 定时调度引擎**：`EphemerisDaemon::run` 内置 30 秒调度循环（支持 FGO 盘点/维护/V2 插件、`mm-daily-routine` 持久化配置与 `script:<id>`）+ `cron.{upsert,list,list_all,delete,trigger_now}` RPC + Flutter 定时面板。
- [x] **`FEAT-CORE-05` 桌面 Toast 与 Webhook 告警中心**：`~/.ephemeris/notify_config.json` 持久化 + `notify.{get_config,save_config,test}` RPC + `ephemeris-cli notify-test` + 自动接入急停、高阶待办与定时巡检事件。
- [x] **`FEAT-FGO-04..14` + `FEAT-UI-03` 低/高阶维护计划实装**：`ephemerisd::fgo_planner` 接入 `fgo-card-enhancer` 与 `fgo-card-seller`（强制 `FEAT-SAFE-03` 24h 双仓新鲜度门禁 + 合并 5★ 白名单与保留数 + 去重入队高阶待办）+ `fgo.plan_maintenance` RPC + `ephemeris-cli plan` + Flutter「高阶审阅」签发 `QuotaToken`。
- [x] **`FEAT-UI-04` / `FEAT-PLUG-01` / `FEAT-FGO-01` / `FEAT-FGO-02`**：插件配置 SQLite 持久化、`.epkg` 热加载、特征包代理同步，以及 `scan_inventory_with_driver` 连续 2 帧确认的盘点中段弹窗看门狗。

---

## Milestone 5（`v1.0.0-rc.33` – `v1.0.0-rc.35`）：V2 全扩展插件与多游戏生态闭环（2026-12-17 – 2026-12-18 完成）

- [x] **T5-01** `[V2]` **`FEAT-V2-01` FGO 礼物箱条件领取 + 友情池连抽与满仓清理流水线**（`rc.35`，`fc507af`）：
  - [plugins/fgo-present-box](plugins/fgo-present-box/src/lib.rs)：按类别/临期/种火堆叠上限筛选领取，硬保护圣晶石与呼符，强制现行所持空位 Fail-Closed 门禁（默认 `dry_run = true`）。
  - [plugins/fgo-fp-gacha](plugins/fgo-fp-gacha/src/lib.rs)：友情池连续 10 连 + 满仓交接搓丸子/一级低星变还循环，物理锁定友情池，永久保护 5 骑友情池稀有从者。
- [x] **T5-02** `[V2]` **`FEAT-V2-02` FGO 无限池抽箱 + 3T 周回战斗辅助**（`rc.35`，`fc507af`）：
  - [plugins/fgo-lottery-farmer](plugins/fgo-lottery-farmer/src/lib.rs)：前 10 箱大奖提前重置 / 第 11 箱起百连抽空重置 + 礼物箱 400 水位守卫与交接；声明式 3T Wave 技能/换人/宝具脚本校验，**物理禁止圣晶石回体**，仅允许受配额约束的指定苹果或自然体力。
- [x] **T5-03** `[V2]` **`FEAT-V2-03` 第二款游戏《MementoMori》（国际服繁中 / MuMu 12）底座、日常收菜与一键工具集**（`mm.2–mm.5` 合并于 `rc.33` `14df5e0`，实机 10 帧标定于 `rc.34` `09df749`）：
  - [plugins/game-mementomori](plugins/game-mementomori/src/lib.rs) & [plugins/mm-daily-routine](plugins/mm-daily-routine/src/lib.rs) & [crates/ephemerisd/src/mm_runner.rs](crates/ephemerisd/src/mm_runner.rs)：完成 10 张 MuMu 12 `1920x1080` 实机截图标定（8 页签底栏、大厅/弹窗/子页锚点与 4 个付费/抽卡禁止区，`inspect_mm_frame` 10/10 精确分类）、9 模块零花钻日常收菜引擎、锚点持久化自动迁移（Schema v2）、Cron 持久化配置联动与 Flutter 专属控制台。
  - [crates/ephemerisd/src/toolkit.rs](crates/ephemerisd/src/toolkit.rs) & [apps/windows-client/lib/pages/toolkit_page.dart](apps/windows-client/lib/pages/toolkit_page.dart)：Android / MuMu 12 一键环境工具集（流式大包分块下载 + 魔数校验、QooApp 直链重定向、`event.toolkit_progress` 实时阶段进度条与操作引导、移除崩溃旧 Go 谷歌安装器并改为 MuMu 官方引导 + 一键冲突清理）。
- [x] **T5-04** `[V2]` **`FEAT-V2-04` 便携本地配置、策略与脚本快照备份 / 恢复**（`rc.35`，`fc507af`）：
  - [crates/ephemerisd/src/backup.rs](crates/ephemerisd/src/backup.rs)：`ephemeris.bundle.v1` JSON 导出/导入（SHA-256 校验、默认脱敏凭证、导入前强制 Cron & 脚本安全静态校验 + Dry-Run 预检），全链路接入 RPC (`config.{export,import}_bundle`)、CLI (`bundle export/import`) 与 Flutter「插件配置」页。
- [x] **V2 全链路贯通**（`rc.35`，`fc507af`）：`core-engine::script` 新增 4 个 V2 步骤原语与 2 套官方 Dry-Run 内置脚本；`ephemerisd::fgo_v2` / `server.rs` / `ephemeris-cli` / Flutter 6 插件动态表单与 V2 Dry-Run 演练台全部接通；CI Windows (`#50218255006`) & Linux (`#50218254758`) 双绿，归档 `ephemeris-v1.0.0-rc.35-windows-x64.zip`。
