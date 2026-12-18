<div align="center">

# Ephemeris · 星历

**纯外部、非侵入、Fail-Closed 的跨游戏手游日常维护与资产安全自动化平台**

*A modular, non-invasive, fail-closed automation platform for daily mobile-game maintenance.*

[![CI - Linux Core](https://github.com/InoriHimea/ephemeris/actions/workflows/ci-linux-core.yml/badge.svg)](https://github.com/InoriHimea/ephemeris/actions/workflows/ci-linux-core.yml)
[![CI - Windows x64](https://github.com/InoriHimea/ephemeris/actions/workflows/ci-windows-build.yml/badge.svg)](https://github.com/InoriHimea/ephemeris/actions/workflows/ci-windows-build.yml)
[![License: AGPL-3.0](https://img.shields.io/badge/core-AGPL--3.0-blue.svg)](LICENSE)
[![Plugin SDK: MIT/Apache-2.0](https://img.shields.io/badge/plugin%20SDK-MIT%20%2F%20Apache--2.0-green.svg)](crates/ephemeris-plugin-sdk)
![Status: release candidate](https://img.shields.io/badge/status-release%20candidate-orange.svg)
![Platform: Windows x64](https://img.shields.io/badge/platform-Windows%20x64-lightgrey.svg)

[特性](#特性) · [快速开始](#快速开始) · [架构](#架构) · [从源码构建](#从源码构建) · [文档](#文档) · [参与贡献](#参与贡献) · [许可证](#许可证)

</div>

---

Ephemeris（星历）通过**截图 + 本地视觉识别 + 标准触控注入**来维护手游账号：盘点仓库、核对锁定状态、规划清理，并在严格的安全护栏内执行。它**不读写游戏内存、不改包、不碰网络通信**，识别不确定时一律停手（Fail-Closed）。

首期官方适配 **《Fate/Grand Order》国服简中版**，并附带 **《MementoMori》** 的每日收菜试运行与一套 Android / MuMu 12 环境工具集。

> **状态：Release Candidate。** V1 + V2 功能代码已收口，Rust 工作区 `fmt` / `clippy -D warnings` / `cargo test --workspace` 全绿；**Windows 实机验收仍在进行中**，请先用 Dry-Run 模式再放开写入，详见 [`TODO.md`](TODO.md)。

## 特性

- **纯外部、非侵入**：只做图像采集、本地推理与标准触控，合规边界清晰。
- **前后台解耦**：`ephemerisd` 守护进程独立运行，关掉 GUI 后仍按 Cron 巡检；GUI 通过本地 IPC 与共享内存 RGBA 环形缓冲重连实时画面。
- **真多开并发**：多个模拟器 / 真机同时挂接，按 `account_profile_id + session_id` 隔离账本与令牌。
- **三通道设备驱动（`core-hal`）**
  - **MuMu 模拟器 12**：`nemu_ipc` 共享内存直采，支持后台静默；支持「应用独立窗口」多显示屏模式（按游戏所在虚拟屏截图与操作）。
  - **雷电模拟器 9**：Windows `WGC` 抓窗。
  - **Android 直连**：免 Root、免装 APK，内置 `scrcpy-server` 高速流与连续触控；另有 `MockReplay` 离线回放驱动，支撑 Linux CI 回归。
- **游戏无关内核 + 插件生态**：`core-ledger` 用通用资产表（`game_id / account_profile_id / container_id / asset_id / attrs_json`）；插件走 Rust Trait 直挂或 `wasmtime` 加载 `.epkg`，正式分发插件强制 **Ed25519** 验签。
- **两级安全执行模型**
  - **低阶全自动**：常规喂种火 / 再临、低星升宝、低星礼装上锁与合成等，仍带 Dry-Run、护栏与审计。
  - **高阶显式二次确认**：`4★/5★` 宝具强化、满破、溢出变还、圣杯与稀缺材料等**只在看板标记为待办，必须由你手动确认**，并叠加 `Quota Token` 核销、拖拽遇保护卡自动降级单点、最终确认框缩略图 `1:1` 复核熔断。
- **随时急停**：全局热键 `F12`（或 `ephemeris-cli panic-stop`）冻结全部会话并撤销活跃令牌。
- **通知**：Windows Toast 与 Webhook（Bark / 飞书 / 企业微信 / Telegram）。

### 已适配内容

| 游戏 / 模块 | 能力 | 对应代码 |
| :--- | :--- | :--- |
| FGO 国服 | 现行所持 + 灵基保管室双仓盘点、锁定态比对、按需加锁、维护计划（升级 / 出售） | [`game-fgo-cn`](plugins/game-fgo-cn) · [`fgo-inventory-scanner`](plugins/fgo-inventory-scanner) · [`fgo-card-enhancer`](plugins/fgo-card-enhancer) · [`fgo-card-seller`](plugins/fgo-card-seller) |
| FGO 国服（V2） | 礼物盒条件领取、友情点抽卡与清理、无限池抽箱（水位保护）、战斗循环校验 | [`fgo-present-box`](plugins/fgo-present-box) · [`fgo-fp-gacha`](plugins/fgo-fp-gacha) · [`fgo-lottery-farmer`](plugins/fgo-lottery-farmer) |
| MementoMori | 每日收菜试运行（MuMu 12 / 繁中） | [`game-mementomori`](plugins/game-mementomori) · [`mm-daily-routine`](plugins/mm-daily-routine) |
| 环境工具集 | MuMu 12 GMS 检测、APK / XAPK 安装、多模拟器宿主机代理与连通性自检 | [`ephemerisd`](crates/ephemerisd) 的 `toolkit` |
| 任务脚本 | 声明式自动化任务脚本的校验与执行 | [`automation-script-spec.md`](docs/specs/automation-script-spec.md) |

## 快速开始

### 1. 获取构建

目前只提供 **Windows x64**。

- **最新开发构建**：到 [Actions](https://github.com/InoriHimea/ephemeris/actions/workflows/ci-windows-build.yml) 打开 `main` 分支最近一次成功的运行，下载产物 `ephemeris-<version>-windows-x64`（保留 30 天）。
- **预发布版本**：见 [Releases](https://github.com/InoriHimea/ephemeris/releases)（仅在打 `v*` Tag 或手动触发时发布，新构建以上面的 Actions 产物为准）。
- **每日 FGO 国服特征包**：`assets-fgo-cn-*` Release，已内置于完整发行包的 `assets/fgo-cn-latest.ephpack`。

发行包内含：`ephemeris_windows_client.exe`（桌面控制台）、`ephemerisd.exe`（守护进程）、`ephemeris-cli.exe`、`fgo-cn-asset-builder.exe`、官方 Android `platform-tools`（`adb`）与特征包。解压即用。

### 2. 运行

1. 启动 `ephemeris_windows_client.exe`，它会自动连接或拉起后台 `ephemerisd`。
2. 在「多开发实时监控台」里选择设备（如 `mumu12://0`）与账号档案。
3. **先开启 Dry-Run 模式**：全流程按实机逻辑执行，但停在最终确认框，绝不点「确定」。

设备 URI：

| 通道 | URI 示例 |
| :--- | :--- |
| MuMu 模拟器 12 | `mumu12://0` |
| 雷电模拟器 9 | `ldplayer9://0` |
| Android 手机（USB / 无线 ADB） | `adb://<serial>` |

### 3. 命令行

```bash
ephemeris-cli status                      # 守护进程状态
ephemeris-cli devices                     # 发现 MuMu 12 / LDPlayer 9 / ADB 设备
ephemeris-cli capture --device mumu12://0 --out live-capture.png
ephemeris-cli inspect --device mumu12://0 --pack assets/fgo-cn-latest.ephpack --out-overlay debug.png
ephemeris-cli scan --help                 # 只读盘点
ephemeris-cli lock-audit --help           # 锁定态与游戏内页面比对
ephemeris-cli panic-stop                  # 全局急停
```

`ephemeris-cli --help` 列出全部子命令（`scan` / `export` / `duplicates` / `auto-lock` / `plan` / `script` / `account` / `mm` / `toolkit` / `bundle` 等）。完整说明见 [用户手册](docs/user-guide.md)。

## 架构

```mermaid
flowchart LR
    GUI["Flutter 桌面控制台<br/>apps/windows-client"] <-->|"IPC + 共享内存 RGBA"| D
    CLI["ephemeris-cli"] <-->|IPC| D
    D["ephemerisd 守护进程<br/>会话 · Cron · 通知 · 急停"] --> E["core-engine<br/>调度 · 拖拽降级 · 二次复核"]
    E --> V["core-vision<br/>ONNX 推理 · 网格切分"]
    E --> L["core-ledger<br/>SQLite WAL 账本 · Quota Token"]
    E --> P["core-plugin-host<br/>Trait 直挂 · Wasmtime .epkg"]
    E --> H["core-hal 设备驱动"]
    H --> M1["MuMu 12"]
    H --> M2["LDPlayer 9"]
    H --> M3["Android / scrcpy"]
    H --> M4["MockReplay"]
```

| 目录 | 职责 |
| :--- | :--- |
| [`crates/core-hal`](crates/core-hal) | 设备驱动与 16:9 视口校准；多显示屏 MuMu 的按应用选屏 |
| [`crates/core-vision`](crates/core-vision) | 共享 ONNX 推理池、动态网格切分、`Fail-Closed` 识别 |
| [`crates/core-ledger`](crates/core-ledger) | 游戏无关的多账号 SQLite 账本、高阶待办队列、`Quota Token`、滚动审计 |
| [`crates/core-engine`](crates/core-engine) | 多实例会话编排、拖拽降级、确认框 `1:1` 复核 |
| [`crates/core-plugin-host`](crates/core-plugin-host) | 插件宿主：Rust Trait 静态加载 + Wasmtime `.epkg` 沙箱 + Ed25519 验签 |
| [`crates/core-ipc`](crates/core-ipc) | JSON-RPC 本地 IPC（Named Pipe / UDS）与共享内存 RGBA 帧环 |
| [`crates/core-bridge`](crates/core-bridge) | Flutter 嵌入的薄桥接层 |
| [`crates/ephemerisd`](crates/ephemerisd) | 后台守护进程 |
| [`crates/ephemeris-cli`](crates/ephemeris-cli) | 命令行运维与调试 |
| [`crates/ephemeris-plugin-sdk`](crates/ephemeris-plugin-sdk) | 插件 SDK 与 ABI 契约（MIT / Apache-2.0） |
| [`apps/windows-client`](apps/windows-client) | Flutter Windows 控制台 |
| [`plugins/`](plugins) | 官方游戏底座与业务插件 |
| [`tools/fgo-cn-asset-builder`](tools/fgo-cn-asset-builder) | FGO 国服卡库与活动加成表的离线 / CI 特征包构建器 |
| [`examples/sample-plugin`](examples/sample-plugin) | 最小插件示例 |

## 从源码构建

**依赖**：Rust stable（版本要求见 [`Cargo.toml`](Cargo.toml) 的 `rust-version`）；构建桌面端需要 Flutter stable；Windows 目标需要 MSVC Build Tools。

```bash
# 校验（与 CI 一致）
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets

# 构建守护进程与 CLI
cargo build --release -p ephemerisd -p ephemeris-cli

# 构建 FGO 国服特征包构建器
cargo build --release -p fgo-cn-asset-builder

# 构建桌面控制台（Windows）
cd apps/windows-client && flutter build windows --release
```

Linux 上可以跑除 Windows 专属驱动（`nemu_ipc` / `WGC`）以外的全部测试；设备相关逻辑通过 `MockReplay` 离线帧回放验证。

## 文档

| 想了解 | 看这里 |
| :--- | :--- |
| 怎么用 | [用户手册](docs/user-guide.md) |
| 怎么写插件 | [插件开发指南](docs/plugin-dev-guide.md) · [`ipc-and-plugin-abi.md`](docs/specs/ipc-and-plugin-abi.md) |
| 为什么这样设计 | [架构设计规格书](docs/architecture/design-spec.md) · [架构决策记录 ADR](docs/architecture/adr-decisions.md) |
| 数据模型 | [`ledger-schema.md`](docs/specs/ledger-schema.md) |
| FGO 视觉与坐标 | [`vision-fgo-cn.md`](docs/specs/vision-fgo-cn.md) |
| MementoMori | [`game-mementomori-spec.md`](docs/specs/game-mementomori-spec.md) |
| 任务脚本 | [`automation-script-spec.md`](docs/specs/automation-script-spec.md) |
| 功能规格与安全红线 | [`feature.md`](feature.md)（已交付：[`feature-m.md`](feature-m.md)） |
| 当前进展与待验收项 | [`TODO.md`](TODO.md)（已完成：[`TODO-m.md`](TODO-m.md)） |
| 版本历史 | [`CHANGELOG.md`](CHANGELOG.md) |

## 安全原则

这些是项目的不可动摇的红线，详见 [`feature.md`](feature.md)：

1. **只观测、不干涉**：不读写游戏内存，不修改安装包，不拦截或伪造网络通信。
2. **Fail-Closed**：画面无法识别、位置不确定、校验不一致时一律中止，不盲点、不猜。
3. **只读优先**：盘点是只读的；写入类操作默认 Dry-Run，且遵守「低阶全自动 / 高阶显式二次确认」两级模型。
4. **不碰解锁红线**：自动化只加锁，不会取消任何锁定。

发现安全问题请按 [`SECURITY.md`](SECURITY.md) 私下报告，不要公开披露。

## 参与贡献

欢迎 Issue 与 PR，尤其是新游戏适配与设备驱动。完整流程与红线见 [`CONTRIBUTING.md`](CONTRIBUTING.md)。

- 提交前请通过上文「校验」三条命令（CI 同样强制 `fmt` 与 `clippy -D warnings`）。
- 新游戏适配请从 [插件开发指南](docs/plugin-dev-guide.md) 与 [`examples/sample-plugin`](examples/sample-plugin) 开始。
- 视觉相关改动请附上对照帧或 `MockReplay` 回归用例，并保持 Fail-Closed 行为。
- 提交信息遵循 Conventional Commits（`feat:` / `fix:` / `docs:` …）。
- 安全漏洞请走 [`SECURITY.md`](SECURITY.md)。

<details>
<summary><b>为什么叫 Ephemeris（星历）？</b></summary>

**Ephemeris** 源自古希腊语 *ἐφημερίς*（*epi-* 每日 + *hēmera* 白昼）：

1. **逐日账簿**：按日记录的清册，对应以通用本地账本（`core-ledger`）为核心的跨游戏盘点与维护。
2. **诸天星历**：每款接入的游戏都像一颗独立星体，用可插拔的底座与插件按各自节律巡检。
3. **观测而不干涉**：星历只从外部精确观测，不篡改天体本身，对应「纯外部视觉自动化 + Fail-Closed」。
4. **不止于单一世界**：与首期适配的 FGO 底色相呼应，命名与顶层架构上又彻底去耦合。

</details>

## 许可证

- **核心引擎与桌面客户端**：[AGPL-3.0](LICENSE)。
- **插件 SDK（`ephemeris-plugin-sdk`）与官方插件**：MIT 或 Apache-2.0 双协议（[MIT](crates/ephemeris-plugin-sdk/LICENSE-MIT) · [Apache-2.0](crates/ephemeris-plugin-sdk/LICENSE-APACHE)），方便社区自由开发各游戏插件。

## 免责声明

本项目是非官方的第三方工具，与任何游戏的开发商、发行商均无关联。使用自动化工具可能违反相关游戏的服务条款，**风险由使用者自行承担**；请务必先在 Dry-Run 模式下验证，并自行备份账号数据。游戏名称、图像与数据归各自权利人所有；FGO 卡库数据来自 [Atlas Academy](https://atlasacademy.io/) 公开 API。
