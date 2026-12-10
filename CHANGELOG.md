# Changelog & 版本迭代记录

本项目所有架构方案演进与后续代码里程碑发版记录均维护于此文件，并通过 Git Annotated Tag 进行版本标记。

---

## [Unreleased / 研发实施路线图规划]

- **`v0.1.0-alpha` (Milestone 1)**：Windows 三通道设备底座（MuMu 12 `nemu_ipc` / 雷电 9 `WGC` / 手机直连 `Scrcpy`）+ `16:9` 视口自动剥离黑边 + Flutter Desktop GPU 纹理直传实时预览。
- **`v0.2.0-alpha` (Milestone 2)**：国服 Atlas Academy 离线特征构建器（含千里眼未来 1 年活动加成表）+ 现行所持与灵基保管室双仓纯只读盘点验证（目标准确率 `≥ 99.9%`）。
- **`v0.5.0-beta` (Milestone 3)**：`core-ledger` SQLite 双仓账本、`Fail-Closed` 分级护栏、`Quota Token` 配额锁、拖拽安全降级单点、确认框缩略图 1:1 复核熔断器及 `wasmtime` 插件动态表单。
- **`v1.0.0` (Milestone 4)**：从者精准喂种火、低星礼装自动搓丸子（CE Bomb）、高低星重复卡牌安全变还完整闭环及静态 CDN 特征包热更新上线。

---

## [spec-v1.1.0] - 2026-12-10（全链路深度对齐定稿 + 三大底层接口规格书）

### 架构定稿与新增规范（Deep-Aligned Baseline）
- **前后台解耦守护进程架构（`ADR-009`）**：确立 `ephemerisd` 守护进程 + `Flutter Desktop` 控制台 + `ephemeris-cli` 分离架构；支持随 UI 自动拉起、最小化托盘与**关闭 GUI 后守护进程继续按内置 Cron 后台巡检**；视频预览采用 OS 共享内存 RGBA 环形缓冲按需直通 `FlutterDesktopTextureRegistrar`。
- **V1 真多开并发与共享推理池（`ADR-010`）**：确立 `(session_id, account_profile_id, game_id)` 全链路隔离与共享 ONNX 推理池，支持多模拟器实例并行清理不同账号/不同游戏。
- **通用跨游戏账本与 `.epkg` 插件契约（`ADR-011`）**：`core-ledger` 采用游戏无关的通用资产 Schema；插件包更名为 `.epkg`，官方插件 M1–M2 走同契约 Rust Trait，M3 启用 `wasmtime` 动态热加载。
- **两级安全自动化执行模型（`ADR-012`）**：确立「低阶全自动（喂种火/普通再临/1~3★升宝/搓 Lv.50/55 锁定小丸子/3★满破与分流）+ 高阶看板高亮待办与显式按钮二次确认（4★/5★升宝/满破/溢出变还、圣杯等稀缺高阶材料）」；礼物箱领取与友情池抽卡划归 V2 插件。
- **跨平台研发 CI 与双通道特征更新（`ADR-013`）**：新增 `Driver::MockReplay` 离线帧回放驱动支撑 Linux 回归测试，确立 GitHub Actions Windows 自动打包与「Releases/镜像 CDN（含代理）+ 本地 `asset-builder`」双通道更新。
- **开源双协议与信任策略（`ADR-014`）**：确立核心 `AGPL-3.0` + 插件 SDK `MIT / Apache-2.0` 双协议，以及正式插件 Ed25519 验签 + 开发者模式未签名调试开关。
- **新增三大底层工程规格书（`docs/specs/`）**：
  - `docs/specs/ledger-schema.md`：SQLite WAL 通用多账号账本、待办队列、`Quota Token` 状态机与 500 条滚动审计表 DDL；
  - `docs/specs/ipc-and-plugin-abi.md`：`ephemerisd` Named Pipe/UDS IPC 协议、共享内存纹理环、`.epkg` 规范与 `EphemerisPlugin` / Wasm Host ABI；
  - `docs/specs/vision-fgo-cn.md`：FGO 国服 `1920×1080` 逻辑坐标锚点、网格切分、特征索引二进制格式、拖拽降级几何规则与 `MockReplay` 规范。

---

## [spec-v1.0.1] - 2026-12-10（正式立项命名 `Ephemeris` 与独立仓库定型）

### 变更与立项定名（Project Identity & Repository Layout）
- **正式命名项目为 `Ephemeris（星历）`（`ADR-008`）**：取代早期临时开发代号 `FGO Auto Studio`，以古希腊语 *ephemeris*（逐日账簿 / 诸天星历表）确立面向多款手游日常清理、仓库盘点与长期安全维护的跨游戏平台定位。
- **独立子目录建仓**：将设计文档、配置与完整 Git 版本演进史整体迁入独立项目目录 `ephemeris/`，同步更新文档内的仓库结构树、ADR 决策与版本标记。

---

## [spec-v1.0.0] - 2026-12-10（V1 架构正式定稿基线）

### 定稿与新增（Finalized Baseline）
- **拍板桌面 Native GUI 框架（`ADR-002`）**：正式锁定 **`Flutter Desktop (Windows x64 AOT) + flutter_rust_bridge v2`**，确立通过 `FlutterDesktopTextureRegistrar` 实现 RGBA 图像帧零编码直传 GPU 预览及基于 `config.schema.json` 动态渲染插件配置表单。
- **定稿 Windows 首期三大设备驱动通道（`ADR-006`）**：
  - **MuMu 模拟器 12**：`nemu_ipc` 共享内存帧读取（`< 8ms`）与后台最小化静默连续触控；
  - **雷电模拟器 9**：Windows `WGC` 硬件窗口抓帧（`< 12ms`）与后台触控消息注入；
  - **Android 手机直连**：USB/无线 ADB 免安装推送微型 `scrcpy-server` 高速流与连续 `MotionEvent` 触控协议（免 Root、免装 APK，完美支持真机长按折线拖拽框选），配合 `20:9 / 21:9` 宽屏装饰边自动剥离映射标准 `1920×1080` 逻辑视口。
- **确立“按卡施策 · Fail-Closed 绝不越界”安全治理宪法（`ADR-007`）**：
  - 制定涵盖 9 大卡牌类别的准入条件与硬红线总表（特征相似度 `< 99.5%` 一律零动作跳过）；
  - 新增 **长按拖拽路径安全降级机制（Drag-to-Tap Fallback）**：拖拽矩形路径内但凡夹杂未锁定的保护卡、高星卡或未知卡，强制禁用拖拽并降级为逐张精准单点；
  - 确立包含 `≥4★` 卡牌的变还批次默认采用“半自动人工终审（停在最后确认弹窗提醒玩家点一下）”的分轨执行策略。

---

## [spec-v0.2.0] - 2026-12-10

### 变更与架构演进（桌面原生锁定、国服适配与高星配额安全闭环）
- **锁定客户端形态与核心语言（`ADR-001`）**：确立按 **方案 A（纯桌面端原生客户端）** 推进，核心业务引擎锁定 **100% Rust**（新增 `core-ledger` 账本安全模块）。
- **完成桌面 Native GUI 全景评测（`ADR-002`）**：横向评测 `Flutter Desktop`、`Iced`、`egui`、`Avalonia / WinUI 3`、`Qt 6`、`Tauri v2` 六大路线。
- **锁定首发区服为 FGO 国服（`ADR-004`）**：引入国服“千里眼 EX”未来 1 年活动加成礼装自动保护机制、B 服 SDK 弹窗/小电视悬浮球干扰处理及从者列表【宝具等级】视图单屏直读。
- **合并搓丸子与高星重复卖卡并重构动态安全护栏（`ADR-005`）**：
  - 支持低星礼装自动上锁底卡、长按拖拽搓丸子及 `3★ 普通礼装`（喂丸子 vs 卖绿方）分流开关；
  - 将 v0.1 静态禁售高星升级为 **「现行所持 + 灵基保管室双仓建账 ➔ 满宝/满破水位校验 ➔ 一次性 `Quota Token` 配额签发 ➔ 确认弹窗缩略图 1:1 复核」** 闭环；自动剔除无金方块的活动赠送 4★ 从者，5★ 礼装默认只读保护。

---

## [spec-v0.1.0] - 2026-12-10

### 新增（初始全局架构设计草案）
- **合规与安全基线**：确立纯外部非侵入式 UI 自动化路线（零内存读写、零改包、零协议劫持）。
- **模块化五层架构与双层插件体系（`ADR-003`）**：划分 UI / Orchestrator / Plugin Host / Vision / HAL 五层，定义游戏底座与业务插件分离的 `.agpkg`（`Pipeline JSON + Wasm`）规范。
- **FGO 初版视觉与静态护栏草案**：提出中心 45% 无遮挡特征区检索 + 四角独立 ROI 识别方案、从者防溢出喂种火草案及四层静态安全护栏。
- **服务端定位**：确立 `100% Local-First` 本地闭环执行 + 首期静态 CDN 特征包热更新与插件 Ed25519 签名分发架构。
