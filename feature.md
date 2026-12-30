# Ephemeris（星历）产品功能规格与红线清单（Feature Specification）

- **对应架构基线**：`spec-v1.1.0` · **当前工程版本**：`v1.0.0-rc.52`（`2026-12-22`）
- **产品定位**：跨游戏日常清理维护与资产安全自动化原生桌面平台（已落地首期官方插件族《Fate/Grand Order》国服简中版 + 第二款长线手游《MementoMori》国际服繁中版）
- **核心设计原则**：纯外部非侵入式 UI 自动化 · 100% 本地优先 · `Fail-Closed` 默认保护绝不越界 · 低阶全自动 + 高阶显式二次确认
- **账本索引**：
  - 已落地功能规格按年月归档总索引 ➔ [feature-m.md](feature-m.md)（最新分区：[2026-12](docs/archive/feature/2026-12.md)）
  - 当前活跃待办与统一测试清单 ➔ [TODO.md](TODO.md) · 已完成研发任务按年月归档 ➔ [TODO-m.md](TODO-m.md)

---

## 一、 不可动摇的安全宪法与明确不做边界（Permanent Non-Goals）

无论未来新增何种游戏插件、自动化脚本或扩展能力，以下红线**永久生效、不可放宽**：

1. **零侵入红线**：❌ 绝不做任何内存读写、APK 破解修改、网络封包拦截/重放或绕过反作弊/CAPTCHA 校验。
2. **零解锁红线（`FEAT-SAFE-01`）**：❌ SDK、Wasm Host ABI、脚本引擎与 `core-hal` 永久不暴露“解锁已锁定卡牌”能力（含成品 `Lv.50/55` 小丸子自动解锁合入高星礼装）。
3. **严格写门禁（`FEAT-SAFE-02`）**：单格特征相似度 `< 0.995` 或与次高候选分差 `< 0.015` 一律判为 `__unknown__` 且默认受保护，严禁点击。
4. **双仓新鲜度与两级执行（`FEAT-SAFE-03..06`）**：高星/稀缺资产写入必须通过双仓新鲜度门禁、人工显式二次确认签发 `Quota Token`、拖拽路径安全降级以及最终确认框 1:1 缩略图独立复核熔断。
5. **零付费货币消耗红线**：所有日常收菜 / 友情池 / 礼物箱 / 周回战斗插件默认硬禁止消耗圣晶石、呼符或钻石，硬禁止触发抽卡/充值区点击。

---

## 二、 已落地功能域归档总览（全量移入月度归档）

| 功能域 | 覆盖编号 | 落地状态 | 归档分区 |
| :--- | :--- | :---: | :--- |
| 平台通用核心、多开、Cron、告警与任务脚本 | `FEAT-CORE-01..07` | 已落地（待统一实机验收） | [2026-12](docs/archive/feature/2026-12.md#一-平台通用核心能力游戏无关agpl-30) |
| 四通道 HAL 驱动与 `16:9` 视口标定 | `FEAT-HAL-01..05` | 已落地（待统一实机验收） | [2026-12](docs/archive/feature/2026-12.md#12-四通道设备驱动与异形屏归一core-hal) |
| Flutter Desktop 控制台与零拷贝 GPU 预览 | `FEAT-UI-01..05` | 已落地（待统一实机验收） | [2026-12](docs/archive/feature/2026-12.md#13-原生控制台-ui-与零编码-gpu-预览flutter-desktop) |
| 通用视觉、SQLite WAL 账本与 `.epkg` Wasm 沙箱 | `FEAT-VIS-01` / `FEAT-LEDGER-01` / `FEAT-PLUG-01..02` | 已落地（待统一实机验收） | [2026-12](docs/archive/feature/2026-12.md#14-通用视觉通用账本与-epkg-插件生态) |
| Fail-Closed 安全护栏体系 | `FEAT-SAFE-01..07` | 已落地并通过对抗测试 | [2026-12](docs/archive/feature/2026-12.md#二-核心安全护栏与两级执行宪法fail-closed已全部落地并受对抗测试守护) |
| FGO 国服 V1 全功能 + 重复统计/按需加锁/锁定态比对 | `FEAT-FGO-01..16` + `inventory.lock_audit` | 已落地（礼装/纹章已实机验收，全量统一测试中） | [2026-12](docs/archive/feature/2026-12.md#三-fgo-国服官方插件族v1--衍生特性--锁定态比对) |
| V2 扩展插件族（礼物箱、友情池、无限池/3T 周回、MementoMori + 工具集、便携备份） | `FEAT-V2-01..04` | 已落地（待统一实机验收） | [2026-12](docs/archive/feature/2026-12.md#四-v2-扩展能力t5-01--t5-04rc33rc35-代码全链路落地) |

---

## 三、 当前活跃规划与待立项特性（Active / Upcoming Proposals）

> 当前 `V1 + V2` 全部既定功能特性已完成开发并归档至 `2026-12` 分区，系统正处于统一实机测试与验收阶段（详见 [TODO.md](TODO.md)）。
> 后续统一测试中衍生的新特性或 V3 远期规划（如更多手游插件底座、云端自托管同步服务、SQLite 历史账本快照整理工具等）将直接在此节登记，开发落地后按当月 `YYYY-MM` 归档至 `docs/archive/feature/YYYY-MM.md`。

### V3 多形态插件生态与插件仓库（2026-12-21 规划，待排期）

> 架构基调：官方内置插件保持 Rust 静态链接 + 外置热更数据包；**不对社区开放原生动态库（`.dll`/`.so`）**（规避 Rust ABI 脆弱性、同进程崩溃、沙箱绕过与 AGPL 链接争议）；社区生态以「**纯声明式包 + Wasm Component 沙箱**」为主力，以「**OS 级受限 IPC 独立进程**」承接重型多语言生态。

- [ ] **`FEAT-V3-01` 统一插件契约与四级信任分层（`Tier 0 ~ Tier 3`）**：统一 `manifest.toml` 的 `runtime.kind`（`declarative` / `wasm_component` / `embedded_script` / `ipc_sandboxed` / `ipc_trusted` / `remote_http`）、最小权限声明 `[permissions]` 与四级信任标识（Tier 0 零代码 / Tier 1 Wasm 沙箱 / Tier 2 OS 隔离 IPC / Tier 3 显式高权限 IPC）。
- [ ] **`FEAT-V3-02` Tier 0 纯声明式插件包（Data-Only Pack）**：支持零代码 `.epkg`（仅含锚点/禁区坐标、状态分类规则、模板图与有向状态机 `pipelines/*.json` + `config.schema.json`），零恶意代码风险、秒级热更、全平台通用，面向绝大多数常规手游日常收菜适配。
- [ ] **`FEAT-V3-03` Tier 1 Wasm Component Model (WIT) 多语言沙箱闭环**：将 `core-plugin-host` 升级为 Wasmtime Component Model + WIT 强类型 ABI（支持 Rust / C / Zig / TinyGo / JS 等多语言 `wit-bindgen` 接入），并在 `ephemerisd` 中打通真实的只读视觉/账本、受控 HAL、脚本与 Cron 调度链路；严格保持零文件/零网络/内存上限/Fuel 熔断与 Ed25519 验签。
- [ ] **`FEAT-V3-04` Tier 2/3 IPC 独立进程插件与 OS 级纵深隔离**：支持 Python / Go / Node / C# / Rust 等重型或带本地 OCR/AI 模型的插件以独立进程（Sidecar）接入；通信走私有管道/stdio + 一次性 Session Token + 只读共享内存帧，所有写操作强制经过宿主禁区、限流、`Quota Token`、确认框复核与 `F12` 急停断链；OS 层叠加 Windows **Job Object + AppContainer/Low Integrity**（无网物理阻断私连 `127.0.0.1` ADB 端口）与 Linux **cgroups v2 + Landlock / 无网命名空间** + `env_clear()` 环境变量净化与看门狗熔断。
- [ ] **`FEAT-V3-05` 嵌入式轻量脚本与远程决策扩展（可选扩展层）**：评估内嵌沙箱脚本引擎（Luau / Rhai，带指令上限且无 IO/OS 权限）服务轻量脚本作者；扩展远程 HTTP/MCP 决策插件通道（仅传脱敏摘要/裁剪图，远端仅出规划建议，执行由本地护栏把关）。
- [ ] **`FEAT-V3-06` 社区插件仓库（Plugin Registry）与桌面端插件市场**：制定可静态托管（Git/CDN）的 `registry.json` 索引与 Ed25519 验签规范，在 Flutter 桌面端提供插件浏览、Tier 0–3 权限分级告知弹窗（高权限二次确认）、一键安装/升级/卸载与运行态资源监控。

### MM 收菜步骤脚本化 `mm_flows.json`（2026-12-22 提出，`MM-SCRIPT-01`，设计定稿待实现）

> 本人提出的架构方向：程序核心不应与动作的具体步骤绑定；流程调整（如新增冒险页领取）不应每次都改 Rust 源码、发版、等 CI。锚点已外置（`mm_anchors.json`），缺的是步骤外置。

- **拆分边界**：编译进二进制的是「能力」——视觉分类（`inspect_mm_frame`）、字形模板库（`mm_templates`）、护栏（禁区/零花钻/失败收尾/急停）、按钮点击原语（等待、验证、容忍无变化）。外置为数据的是「编舞」——每个任务的锚点键序列、每步的策略参数（等待时长、是否可跳过、失败是否容忍）。
- **格式**：版本化 `~/.ephemeris/mm_flows.json`（或随包内置默认 + 用户可覆盖），`tasks.<task_id>.steps[]`；每步 `{anchor_key, label, wait_ms?, skippable?, tolerate_no_change?, guard?}`——**只引用锚点键名，不写裸坐标**。规划器（`plan_daily_harvest`）改为从该文件展开 `MmHarvestStagePlan`，保留现有全部规划期校验（锚点存在、边界内、禁区拒绝）——fail-closed 不变量留在核心，数据改不掉。
- **不做**：Wasm/T6 插件对本需求过重（T6 面向的是第三方生态，不是自家日常调步）；不做任意坐标点击（那是禁区绕过）；模板映射（`button_template_for`）随锚点元数据走，不进流程文件。
- **导航许可不进流程文件**（2026-12-23，随 `VipDailyGiftClaim` 落地确立）：某些步骤需要「进入付费入口页但只做免费操作」（如大厅精選組合→鑽石商店→VIP 免费福利）。这类「单步骤对单禁区的导航许可」由核心代码用 `navigation_zone_permit(anchor_key, zone_id)` 固定授予，`mm_flows.json` 不可自行声明豁免——否则配置就能绕过禁区。场景内购买禁区（如 VIP 页 750 钻购买）用 `vip_privileges_forbidden_zones()` 独立表，**不进全局 `forbidden_zones`**（其屏幕位置与大厅功能栏重叠，进全局会误伤礼物箱/好友阶段），由对应场景的运行时门禁套用。判定优先的固定动作实例：活动签到优先级块（rc.57）、VIP 每日福利 `vip_step_gate`（逐步校验预期场景 + 可领红点 + 落点非购买区，已领取进入 close-out 收尾回大厅）。
- **实现顺序**：rc.51（空领取/礼物箱关闭/加载页）发版并实机验证后，先补 adventure 页领取（`MM-FLOW-02` ③）让 `plan_daily_harvest` 的第三种扩展场景落地，再动 schema——避免设计两遍。

### MM 培养建议与推荐队伍（2026-12-22 提出，未排期）

> 来源：時空洞窟活动版第三层，当前队伍打不过活动点时，需要「结合已有角色给出后续培养建议与推荐队伍」。
- [ ] **`FEAT-MM-ROSTER` MementoMori 角色盘点 + 队伍推荐**：只读扫描己方角色列表（等级/星级/属性/战力），按目标关卡（敌方阵容与战力）给出推荐队伍与最短培养路径；只读、不点任何会改变账号状态的按钮。前置：角色一覽页的翻页/识别方案（可参考 FGO 盘点的翻页+字形匹配栈）。与自动打洞窟的败北保护配合：战力不足时输出建议而不是硬打。
  - 用例二（2026-12-24 本人提出）：公會討伐戰「挑戰」选队——挑戰可刷新最大伤害拿更多奖励，首次必须挑战一次掃蕩才解锁；需按当前角色给出最优阵容。约束：掃蕩确认框写明按「上次挑戰」总伤害结算，弱队挑戰可能降低后续掃蕩收益。现状：收菜只做掃蕩，不点挑戰。
- [ ] **`FEAT-MM-TRAINING` MementoMori 角色养成单独成功能**（2026-12-28 本人提出，rc.65 反馈第 7 项，`MM-FLOW-11`；未设计）
  - 要求：角色页面的养成（升级 / 强化等）从每日收菜里分出来，作为独立功能执行，不混在日常流程中。
  - 已知约束：本人此前定的规则「强化和升级选最低等级」「金币商品可以买」继续适用；钻石消费一律取消；不猜坐标。
  - 前置：角色页、养成页及其确认弹窗的 `1920x1080` 截图；养成对象与停止条件（升到多少级、消耗上限）需本人确认后再设计。可与 `FEAT-MM-ROSTER` 的角色识别共用。

### 文档与开源体验（2026-12-18 提出，未排期）

- [ ] **README 英文版 `README.en.md`**：当前 README 只有中文；若面向国际社区，需要英文版并在 README 顶部互链。
- [ ] **README 截图 / 演示图**：仓库目前没有任何图片资源；需要在不含账号信息的前提下录制控制台、盘点与高阶审阅页截图后再补。
- [ ] **GitHub 社区文件**：`.github/ISSUE_TEMPLATE/` 与 `PULL_REQUEST_TEMPLATE.md`，把 `CONTRIBUTING.md` 要求的版本号、设备通道、脱敏日志固化为表单。
