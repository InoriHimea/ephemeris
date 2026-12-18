# Ephemeris（星历）

> **模块化 · 原生桌面客户端 · 插件化扩展 · 前后台解耦** 的跨游戏日常清理维护与资产安全自动化平台（首期官方适配：《Fate/Grand Order》国服简中版）

- **当前基线版本**：`spec-v1.1.0`（完成前后台解耦守护进程、真多开并发、两级安全执行模型与三大底层接口规格书定稿）
- **当前工程阶段**：架构与底层接口规格全部定稿，待用户评审后启动 `M1 (v0.1.0-alpha)` Rust Workspace 搭建
- **开源协议**：核心引擎与桌面客户端采用 **`AGPL-3.0`**；插件开发套件（`ephemeris-plugin-sdk`）与 `.epkg` ABI 规范采用 **`MIT / Apache-2.0`** 双协议，欢迎社区自由开发各游戏插件
- **核心技术栈**：`Rust` 守护进程 (`ephemerisd`) + `Flutter Desktop (Windows x64)` 控制台 + `Named Pipe IPC / 共享内存 GPU 纹理直传` + `Wasmtime` 插件沙箱 (`.epkg`) + `ONNX Runtime` + `SQLite (WAL)`

### 为什么叫 Ephemeris（星历）？

**Ephemeris** 源自古希腊语 *ἐφημερίς*（*epi-* 每日 + *hēmera* 白昼），承载项目面向多款手游日常清理与长期维护的四重内核：

1. **词源本义「逐日账簿」**：古典语境中意为按日记录的日记账与清册，直指本平台以通用本地账本（`core-ledger`）为核心的跨游戏仓库盘点、冗余清理与资产维护使命；
2. **天文意涵「诸天星历」**：精密推演诸星周期运转的星历表——每一款接入的游戏都如一颗独立星体，以可插拔的 `.epkg` 底座与功能插件按各自节律有条不紊地完成日常巡检；
3. **工程哲学「观测而不干涉」**：星历只从外部精密观测、绝不篡改天体本身，与本项目 **纯外部非侵入式视觉自动化 + Fail-Closed 绝不越界** 的最高安全准则一脉相承；
4. **气质兼容「始于迦勒底，不止于单一世界」**：既与首期适配的 FGO 观星底色自然呼应，又在命名与顶层架构上彻底去耦合，面向全品类长线手游日常维护演进。

---

## 核心特性与设计亮点（`spec-v1.1.0` 基线）

1. **纯外部非侵入式安全合规**：仅通过图像帧采集、本地视觉推理与标准触控注入工作，绝不读写游戏内存、不改包、不劫持网络通信。
2. **前后台解耦的双模守护进程（`ephemerisd` + Flutter 控制台）**：
   - 启动 Flutter 桌面端时自动拉起/挂载本地 `ephemerisd` 核心服务，支持**最小化托盘**或**彻底退出 GUI 释放显存/内存，后台守护进程继续按内置 Cron 调度执行定时巡检与挂机**；
   - 重新打开 GUI 时通过本地 Named Pipe IPC 与 **OS 共享内存 RGBA 环形缓冲**零编码无缝重连 GPU 实时画面，并提供 `ephemeris-cli` 命令行控制；
   - 内置 Windows Toast 系统通知与 Webhook（Bark / 飞书 / 企微 / Telegram），在任务完成、异常熔断或高阶待办需人工二次确认时即时推送。
3. **V1 即支持真多开并发 + Windows 三通道极速驱动（`core-hal`）**：
   - 支持同时挂接多个模拟器实例/真机并行维护不同账号或不同游戏（如 `MuMu-0` 搓 FGO 丸子 + `MuMu-1` 跑另一款游戏），按 `account_profile_id + session_id` 严格隔离账本与令牌，共享 ONNX 推理池避免内存倍增；
   - **MuMu 模拟器 12**（`nemu_ipc` 共享内存 `< 8ms`，最小化后台静默）、**雷电模拟器 9**（`WGC` `< 12ms`，后台不抢鼠标）、**Android 手机直连**（免 Root 免装 APK 的内置 `scrcpy-server` `~20ms` 高速流与连续触控），外加 **`Driver::MockReplay`** 离线帧回放驱动支撑 Linux CI 全自动回归测试。
4. **跨游戏通用内核 + `.epkg` 双层插件生态**：
   - `core-ledger` 采用完全游戏无关的通用资产表（`game_id / account_profile_id / container_id / asset_id / attrs_json`），官方插件 M1–M2 通过同契约 Rust Trait 高效开发，M3 启用 `wasmtime` 动态热加载 `.epkg`；
   - 正式分发插件强制校验 **Ed25519 数字签名**，同时提供「开发者模式」开关支持本地加载未签名插件调试。
5. **FGO 国服初版业务与「低阶全自动 + 高阶显式二次确认」安全宪法**：
   - **双仓全量盘点 + 千里眼 EX**：强制同步【现行所持 + 灵基保管室】，联动国服滞后日服约 1 年的版本周期自动保护未来 1 年有活动加成的概念礼装；
   - **低阶全自动**：从者常规喂种火 + 普通素材自动灵基再临、`1★~3★` 常规从者自动升至 5 宝、低星礼装自动上锁并制造 `Lv.50/55` 小丸子（搓满锁定入库，绝不碰解锁红线）、`3★` 普通礼装自动满破与喂丸子/卖绿方一键分流；
   - **高阶显式二次确认**：`4★/5★` 重复从者宝具强化、`4★/5★` 礼装满破、`4★/5★` 满宝/满破溢出变还，以及圣杯/传承结晶/金芙芙等稀缺高阶材料操作，**均只在看板高亮标记为待办，必须由用户主动点击二次确认按钮后方可执行**，并在执行链路末端叠加 `Quota Token` 令牌核销、拖拽遇保护卡自动降级单点与最终确认弹窗缩略图 1:1 独立复核熔断。

---

## 文档导航

### 顶层架构、功能规划与决策文档

| 文档路径 | 说明 |
| :--- | :--- |
| [`feature.md`](feature.md) | **产品功能规格与红线清单（`FEAT-*`）**（核心安全宪法、Non-Goals 与活跃规划入口） |
| [`feature-m.md`](feature-m.md) | **已完成功能规格按年月归档总索引**（按 `docs/archive/feature/YYYY-MM.md` 分区管理） |
| [`TODO.md`](TODO.md) | **当前活跃待办与统一实机验收清单**（双向关联 `FEAT-*`、聚焦当前测试与验收门禁） |
| [`TODO-m.md`](TODO-m.md) | **已完成研发任务按年月归档总索引**（按 `docs/archive/todo/YYYY-MM.md` 分区管理） |
| [`docs/architecture/design-spec.md`](docs/architecture/design-spec.md) | **Ephemeris 架构设计规格书全文（`spec-v1.1.0`）**（五层前后台解耦架构、真多开并发模型、三通道 HAL、两级执行模型与 9 类卡牌安全总表） |
| [`docs/architecture/adr-decisions.md`](docs/architecture/adr-decisions.md) | **架构决策记录（ADR-001 ~ ADR-014）**（完整记录 GUI 评测、命名立项、守护进程解耦、多开隔离、两级安全执行与 AGPL/MIT 双协议决议） |
| [`CHANGELOG.md`](CHANGELOG.md) | **版本迭代与演进日志**（记录 `spec-v0.1.0` ➔ `spec-v1.1.0` 及后续研发里程碑） |

### 底层工程接口详细规格书（`docs/specs/`）

| 文档路径 | 说明 |
| :--- | :--- |
| [`docs/specs/ledger-schema.md`](docs/specs/ledger-schema.md) | **SQLite 通用多游戏账本、高阶待办队列、`Quota Token` 状态机与 500 条滚动审计表 DDL 规范** |
| [`docs/specs/ipc-and-plugin-abi.md`](docs/specs/ipc-and-plugin-abi.md) | **`ephemerisd` 本地 IPC 协议、共享内存 RGBA 纹理环、`.epkg` 插件包规范与 `EphemerisPlugin` / Wasm Host ABI 定义** |
| [`docs/specs/vision-fgo-cn.md`](docs/specs/vision-fgo-cn.md) | **FGO 国服 `1920×1080` 逻辑坐标锚点、动态网格切分、特征索引二进制格式、拖拽安全降级几何判定与 `MockReplay` 规范** |

---

## 版本迭代标记总览（Git Tags）

可通过 `git tag -n9` 或 `git log --decorate --stat` 查看仓库内完整的设计演进轨迹：

| Git Tag | 迭代阶段 | 核心里程碑摘要 |
| :--- | :--- | :--- |
| `spec-v0.1.0` | 第一轮草案 | 确立非侵入式五层架构、`Wasm + Pipeline` 双层插件机制、中心无遮挡卡牌识别与静态四层护栏 |
| `spec-v0.2.0` | 第二轮演进 | 锁定桌面端方案 A 与 Rust 核心、完成 6 大桌面 GUI 评测、确立国服千里眼保护与高星 `Quota Token` 配额变还闭环 |
| `spec-v1.0.0` | V1 正式定稿 | 拍板 `Flutter Desktop + FRB v2`、定稿 `Windows + MuMu 12 + 雷电 9 + 手机 Scrcpy 直连` 三通道 HAL、确立 `Fail-Closed` 按卡分级不越界宪法 |
| `spec-v1.0.1` | 立项定名建仓 | 正式定名 `Ephemeris（星历）`，确立跨游戏日常清理维护平台定位，迁入独立子目录仓库 `ephemeris/` 并补充 `ADR-008` |
| **`spec-v1.1.0`** | **全链路对齐定稿** | **确立 `ephemerisd` 前后台解耦守护进程 + 真多开并发、通用资产账本与 `.epkg` 规范、低阶全自动/高阶二次确认两级模型、`AGPL-3.0 + MIT/Apache-2.0` 双协议及三大底层接口规格书** |

---

## 目标工程目录规划（待 M1 阶段创建）

```text
ephemeris/
├── .github/workflows/           # CI/CD：Linux Rust 回归测试 / Windows 客户端自动构建 / 每日 FGO 特征包构建发布
├── docs/
│   ├── architecture/            # 架构设计规格书 (design-spec.md) 与 ADR 决策记录 (adr-decisions.md)
│   └── specs/                   # 底层接口规格书 (ledger-schema.md / ipc-and-plugin-abi.md / vision-fgo-cn.md)
├── crates/                      # Rust 通用核心工作区（AGPL-3.0，100% 游戏无关）
│   ├── ephemeris-plugin-sdk/    # 插件 SDK 与 ABI 契约（MIT / Apache-2.0 独立双协议，供官方与社区插件依赖）
│   ├── core-hal/                # 设备驱动：mumu12_ipc / ldplayer9_wgc / android_scrcpy / mock_replay + 16:9 视口校准
│   ├── core-vision/             # 视觉引擎：共享 ONNX 推理池、动态网格切分、中心无遮挡检索与四角 ROI
│   ├── core-ledger/             # 通用账本：SQLite WAL 多账号隔离、高阶待办队列、Quota Token 与滚动审计
│   ├── core-engine/             # 调度引擎：多实例并发 Session 池、Cron 定时巡检、拖拽降级、确认框 1:1 复核
│   ├── core-plugin-host/        # 插件宿主：Rust Trait 直挂 + Wasmtime .epkg 沙箱 + Ed25519 签名校验
│   ├── core-ipc/                # 本地 IPC（Named Pipe / UDS）与 OS 共享内存 RGBA 帧环形缓冲协议
│   ├── ephemerisd/              # 后台守护进程主程序（支持随 UI 拉起与独立后台驻留）
│   ├── ephemeris-cli/           # 命令行运维与调试工具
│   └── core-bridge/             # Flutter 嵌入薄桥接层（FRB v2 + 共享内存映射至 FlutterDesktopTextureRegistrar）
├── apps/
│   └── windows-client/          # Flutter Desktop Windows 控制台（多开并发监控台、资产看板、动态表单、托盘管理）
├── plugins/                     # 官方游戏底座与业务插件（打包为 .epkg，首期 FGO 国服，后续横向扩展多游戏）
│   ├── game-fgo-cn/             # FGO 国服底座（简中导航图、B服弹窗/悬浮球看门狗、宝具视图切换）
│   ├── fgo-inventory-scanner/   # 插件 1：现行所持 + 灵基保管室双仓盘点
│   ├── fgo-card-enhancer/       # 插件 2：低阶自动喂种火/再临/1~3★升宝/搓小丸子 + 高阶升宝/满破/圣杯二次确认执行
│   └── fgo-card-seller/         # 插件 3：低星清仓 + 高星溢出二次确认 Quota Token 变还
└── tools/
    └── fgo-cn-asset-builder/    # Atlas Academy CN 卡库 + JP 未来一年千里眼活动加成表离线/CI 构建器
```
