# FGO Auto Studio

> **模块化 · 原生桌面客户端 · 插件化扩展** 的非侵入式手游自动化工具（首期适配：《Fate/Grand Order》国服简中版）

- **当前基线版本**：`spec-v1.0.0`（V1 架构正式定稿基线）
- **当前工程阶段**：架构规格与技术选型已定稿，待启动 `M1 (v0.1.0-alpha)` 核心底座开发
- **核心技术栈**：`Rust` 核心引擎 + `Flutter Desktop (Windows x64)` + `flutter_rust_bridge v2` + `Wasmtime` 插件沙箱 + `ONNX Runtime` + `SQLite`

---

## 核心特性与设计亮点（V1 基线）

1. **纯外部非侵入式安全合规**：仅通过图像帧采集、本地视觉推理与标准触控注入工作，绝不读写游戏内存、不改包、不劫持网络通信。
2. **Windows 首期三通道极速设备驱动（`core-hal`）**：
   - **MuMu 模拟器 12**：`nemu_ipc` 共享内存直读（`< 8ms`）+ 窗口最小化后台静默挂机；
   - **雷电模拟器 9**：Windows `WGC` 硬件窗口抓帧（`< 12ms`）+ 后台不抢鼠标挂机；
   - **Android 手机直连**：USB / 无线 ADB 免安装内置微型 `scrcpy-server` 高速流与连续触控协议（**免 Root、手机免装 APK**，完美支持真机长按折线拖拽框选与 `20:9/21:9` 宽屏蓝边自动剥离归一化）。
3. **双层热插拔插件架构（`.agpkg`）**：游戏底座插件（`game-fgo-cn`）与业务功能插件分离，结合声明式 `Pipeline JSON` 与 `WebAssembly` 安全沙箱，客户端依据 `config.schema.json` 自动渲染原生配置表单。
4. **FGO 国服初版业务与“Fail-Closed 绝不越界”护栏**：
   - **双仓全量盘点**：强制同步扫描【现行所持 + 灵基保管室】建立本地 SQLite 持仓账本，联动国服 **“千里眼 EX”** 自动保护未来 1 年内有活动加成的概念礼装；
   - **强化与低星搓丸子**：从者防经验溢出喂种火；低星礼装底卡即时自动上锁、长按拖拽极速搓丸子，支持 `3★ 普通礼装` 喂丸子/卖绿方一键分流；
   - **高低星分级安全变还**：基于双仓满宝/满破水位签发精确到 `Card ID × 数量` 的一次性 **`Quota Token`**，配合**拖拽遇保护卡自动降级逐张单点**、**最终确认弹窗缩略图 1:1 独立复核熔断**以及**高星批次默认半自动终审**，确保零误删越界。

---

## 文档导航

| 文档路径 | 说明 |
| :--- | :--- |
| [`docs/architecture/design-spec.md`](docs/architecture/design-spec.md) | **V1 架构设计规格书全文**（含修订履历、五层架构、三通道 HAL、9 类卡牌安全边界总表与里程碑） |
| [`docs/architecture/adr-decisions.md`](docs/architecture/adr-decisions.md) | **架构决策记录 (ADR-001 ~ ADR-007)**（含 6 大桌面 Native GUI 框架横向评测矩阵与选型依据） |
| [`CHANGELOG.md`](CHANGELOG.md) | **版本迭代与演进日志**（记录 `spec-v0.1.0` ➔ `spec-v0.2.0` ➔ `spec-v1.0.0` 及后续研发路线图） |

---

## 版本迭代标记总览（Git Tags）

可通过 `git tag -n9` 或 `git log --decorate --stat` 查看仓库内完整的设计演进轨迹：

| Git Tag | 迭代阶段 | 核心里程碑摘要 |
| :--- | :--- | :--- |
| `spec-v0.1.0` | 第一轮草案 | 确立非侵入式五层架构、`Wasm + Pipeline` 双层插件机制、中心无遮挡卡牌识别与静态四层护栏 |
| `spec-v0.2.0` | 第二轮演进 | 锁定桌面端方案 A 与 Rust 核心、完成 6 大桌面 GUI 评测、确立国服千里眼保护与高星 `Quota Token` 配额变还闭环 |
| **`spec-v1.0.0`** | **V1 正式定稿** | **拍板 `Flutter Desktop + FRB v2`、定稿 `Windows + MuMu 12 + 雷电 9 + 手机 Scrcpy 直连` 三通道 HAL、确立 `Fail-Closed` 按卡分级不越界宪法** |

---

## 目标工程目录规划（待 M1 阶段创建）

```text
fgo-auto-studio/
├── docs/architecture/          # 架构设计规格书与 ADR 决策记录（已就绪）
├── crates/                     # Rust 核心引擎工作区 (core-hal / core-vision / core-ledger / core-engine / core-plugin-host / core-bridge)
├── apps/windows-client/        # Flutter Desktop Windows 原生客户端壳层
├── plugins/                    # 官方插件源码 (game-fgo-cn / fgo-inventory-scanner / fgo-card-enhancer / fgo-card-seller)
└── tools/fgo-cn-asset-builder/ # Atlas Academy 国服卡库特征与千里眼活动保护表离线构建器
```
