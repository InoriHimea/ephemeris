# Ephemeris（星历）架构设计规格书（V1.1 全链路定稿基线）

- **项目名称**：**Ephemeris（星历）** — 跨游戏日常清理维护与资产安全自动化平台
- **当前版本**：`spec-v1.1.0`（V1.1 全链路定稿基线 / Deep-Aligned Baseline）
- **状态**：架构与底层接口规格已全部对齐定稿（Approved Baseline — 待评审 `docs/specs/` 后进入 M1 开发）
- **开源协议**：核心引擎与桌面控制台 **`AGPL-3.0`**；插件 SDK（`ephemeris-plugin-sdk`）与 `.epkg` ABI 规范 **`MIT / Apache-2.0`**
- **目标平台**：Windows 10/11 (x64) 原生客户端与后台守护进程（连接 MuMu 12 / 雷电 9 / Android 手机直连），Linux 宿主机承担跨平台 Rust 核心单测与 CI
- **首发适配**：《Fate/Grand Order》（FGO）国服（简中 B 服 / 官服 UI），架构 100% 游戏无关，原生支持多游戏多开扩展

## 文档版本修订履历（Revision History）

| 版本号 (Git Tag) | 日期 | 状态 | 核心迭代内容与架构演进摘要 |
| :--- | :--- | :--- | :--- |
| **`spec-v0.1.0`** | 2026-12-10 | 初始草案 | 提出纯外部非侵入式 UI 自动化原则、五层模块化架构、`Wasm + Pipeline JSON` 双层插件规范、FGO 中心无遮挡特征识别、四层静态安全护栏及静态 CDN 先行服务端架构。 |
| **`spec-v0.2.0`** | 2026-12-10 | 二轮演进 | 锁定桌面端原生客户端与 100% Rust 核心引擎；输出 6 大桌面 Native GUI 横向评测（`ADR-002`）；锁定 FGO 国服首发并引入“千里眼”未来 1 年活动加成礼装自动保护；重构为双仓建账 + `Quota Token` 配额变还闭环。 |
| **`spec-v1.0.0`** | 2026-12-10 | V1 定稿 | 正式拍板 GUI 为 `Flutter Desktop + FRB v2`；确立 `Fail-Closed` 9 大类卡牌红线表与拖拽自动降级逐张单点机制；定稿 Windows + MuMu 12 + 雷电 9 + Android 手机 Scrcpy 三通道 `core-hal` 规格。 |
| **`spec-v1.0.1`** | 2026-12-10 | 立项定名 | 正式定名为 **`Ephemeris（星历）`**（`ADR-008`），确立跨游戏日常清理维护平台定位，迁入独立子目录仓库 `ephemeris/`。 |
| **`spec-v1.1.0`** | 2026-12-10 | **全链路定稿** | 新增 6 项深度决议（`ADR-009 ~ ADR-014`）：① **`ephemerisd` 前后台解耦守护进程 + 共享内存纹理直传 + 内置 Cron 调度**；② **V1 原生真多开并发与共享 ONNX 推理池**；③ **游戏无关通用 `core-ledger` + `.epkg` 插件契约**；④ **“低阶全自动 + 高阶看板高亮待办与二次确认执行”两级安全模型**；⑤ **Linux 核心测试 + `MockReplay` + GitHub Actions Windows CI 与双通道特征包更新**；⑥ **`AGPL-3.0` 核心 + `MIT/Apache-2.0` 插件 SDK 双协议**，并同步产出 `docs/specs/` 三大底层接口规格书。 |

---

## 一、 合规底线与前后台解耦架构（`ephemerisd` + Flutter Console）

> [!IMPORTANT]
> **非侵入式合规底线**：Ephemeris 严格遵循纯外部 UI 自动化路线（屏幕图像帧捕获 + 本地计算机视觉/OCR + 标准触控事件注入），**绝不**读写游戏进程内存、不解包篡改 APK、不劫持或伪造网络封包。

### 1.1 双模运行架构（守护进程 + 轻量原生控制台）

为兼顾“打开即用的桌面端原生体验”与“多游戏定时日常巡检时可彻底关闭 GUI 释放显存/内存”的诉求，系统采用 **前后台解耦的双进程架构**：

- **`ephemerisd`（Rust 后台核心守护进程）**：
  - 统一承载多设备并发会话池、内置 Cron 定时调度器、`core-hal`、`core-vision`（共享 ONNX 推理池）、`core-ledger`（SQLite WAL）、`core-engine`、`core-plugin-host` 及通知推送模块（Windows Toast / Webhook）；
  - 当 Flutter 桌面端启动时，自动检测本地 IPC 端点；若 `ephemerisd` 未运行则静默拉起托管，用户无需手动配置后台服务；
  - 当用户关闭 Flutter 窗口时，可在设置中自由选择 **「最小化至系统托盘」** 或 **「彻底退出 GUI 释放显存，守护进程继续后台值守」**；随时再次打开 GUI 或通过 **`ephemeris-cli`** 均可无缝重连恢复全部会话状态。
- **`apps/windows-client`（Flutter Desktop Windows x64 AOT 控制台）**：
  - Dart AOT 编译为 Windows 原生机器码（零 WebView），通过极薄嵌入层 `core-bridge`（`flutter_rust_bridge v2`）与 `ephemerisd` 通信；
  - **控制面**：通过本地 IPC（Windows Named Pipe `\\.\pipe\ephemerisd` / Linux UDS）收发异步 RPC 指令与实时事件流；
  - **视频预览面（零编码零拷贝）**：仅当 GUI 订阅某个活跃会话预览时，`ephemerisd` 才将该会话的 `RGBA` 原始帧写入 **OS 共享内存双/三缓冲环（Windows `CreateFileMappingW`）**，`core-bridge` 直接将共享内存指针注册到 **`FlutterDesktopTextureRegistrar`** 送入 GPU 渲染（`< 2%` CPU 占用）；当 GUI 关闭或切出预览页时，守护进程立即停止共享内存帧复制，零额外开销。

```mermaid
flowchart TB
    subgraph CLIENTS["客户端控制层（可随时启停 / 热重连）"]
        GUI["Flutter Desktop 控制台 (Windows x64 AOT)<br/>多开监控台 · 资产看板 · 高阶待办确认 · 动态插件表单"]
        CLI["ephemeris-cli (命令行控制 / 诊断)"]
        BRIDGE["core-bridge (薄 Rust FFI)<br/>FRB v2 + FlutterDesktopTextureRegistrar"]
        GUI <--> BRIDGE
    end

    subgraph IPC["本地通信与零拷贝总线"]
        PIPE["Named Pipe / UDS (控制指令 · 状态流 · 告警推送)"]
        SHM["OS 共享内存 RGBA 环形缓冲 (按 SessionId 按需开启)"]
    end

    subgraph DAEMON["ephemerisd — Rust 核心守护进程 (100% 游戏无关，AGPL-3.0)"]
        SCHED["多开 Session 池 + 内置 Cron 定时巡检 + 通知器 (Toast/Webhook)"]
        ENG["core-engine: 分层状态机 · 异常看门狗 · 拖拽安全降级 · 确认框 1:1 复核"]
        HOST["core-plugin-host: EphemerisPlugin Trait + Wasmtime .epkg 沙箱 + Ed25519 验签"]
        LEDGER["core-ledger: 通用多账号 SQLite WAL 账本 · 高阶待办队列 · Quota Token · 审计"]
        VIS["core-vision: 共享 ONNX 推理池 · 16:9 视口校准 · 动态网格切分 · 特征检索"]
        HAL["core-hal: MuMu12 IPC / LDPlayer9 WGC / Android Scrcpy / MockReplay"]
    end

    BRIDGE <--> PIPE <--> SCHED
    CLI <--> PIPE
    HAL -.->|"按需写入"| SHM -->|"GPU 纹理直通"| BRIDGE
    SCHED --> ENG
    ENG --> HOST
    HOST --> VIS
    HOST --> LEDGER
    ENG --> HAL
    VIS --> HAL
```

---

## 二、 V1 真多开并发模型与四通道设备驱动（`core-hal`）

### 2.1 多实例并发隔离设计
Ephemeris 从 V1 起原生支持**多模拟器/多设备并行维护不同账号或不同游戏**（例如 `MuMu-0` 挂 FGO 搓丸子，同时 `MuMu-1` 跑另一款游戏日常）：
- **强隔离标识**：每个并发会话绑定唯一元组 `(session_id, device_uri, account_profile_id, game_id)`；
- **账本与配额零串号**：SQLite 开启 `WAL` 模式，所有仓库快照、保留水位、待确认高阶动作与 `Quota Token` 均按 `account_profile_id` 物理分区，防止多开账号互相污染配额；
- **共享推理池降内存**：`core-vision` 在进程内维护全局共享的线程安全 ONNX Session 池与有界异步推理队列，多开 2~4 个实例不重复加载模型权重，大幅降低内存与显存占用；
- **并发急停控制**：支持单会话独立暂停/恢复/停止，同时保留 Windows 全局热键 **`F12` 一键熔断全部活跃会话**。

### 2.2 四通道统一设备驱动矩阵

`core-hal` 向上暴露统一异步原语（`capture_rgba_frame`、`tap`、`swipe`、`long_press_drag_polyline`）：

| 设备驱动通道 | 图像帧捕获方案（目标延迟） | 触控与复合手势注入方案 | 运行形态与关键工程特性 |
| :--- | :--- | :--- | :--- |
| **1. MuMu 模拟器 12**<br/>(`Driver::MuMu12`) | `external_renderer_ipc.dll` (`nemu_ipc`) 按 `instance_index` 共享内存直读（**`< 8ms`**） | `nemu_ipc` 连续触控事件（支持多实例独立句柄） | **支持多开窗口最小化 / 后台完全静默挂机**，不抢占电脑前台焦点与物理鼠标 |
| **2. 雷电模拟器 9**<br/>(`Driver::LDPlayer9`) | 按 `ldconsole` 索引绑定 `HWND`，`WGC` 硬件抓窗 / 共享缓冲（**`< 12ms`**），ADB 兜底 | 雷电后台触控消息流 / 连续 `MotionEvent` | **支持多开窗口后台无感置后挂机**（检测到最小化停止渲染时自动提醒切换置后态） |
| **3. Android 手机直连**<br/>(`Driver::AndroidDirect`) | 按 ADB Serial 免安装推送微型 **`scrcpy-server`** 建立高速流解码（**`15~25ms`，60fps**） | 复用 **Scrcpy Control Socket (`INJECT_TOUCH_EVENT`)** 免 Root 注入毫秒级连续触控 | **免 Root、手机免装 APK、免开无障碍**；完美支持真机原地长按激活多选再折线拖拽框选 |
| **4. 离线回放驱动**<br/>(`Driver::MockReplay`) | 从本地目录按帧序列读取 PNG/RGBA 截图（`< 1ms`） | 记录所有触控/拖拽坐标轨迹并做契约断言 | **支撑 Linux 宿主机与 GitHub Actions CI 无模拟器全栈视觉/账本/安全护栏回归测试** |

### 2.3 `16:9` 视口自动标定器
针对 `20:9 / 21:9` 宽屏手机左右装饰边或 `4:3` 平板上下黑边，握手阶段自动检测中心 `16:9` 有效游戏视口，建立 `Logical(1920×1080) <-> Physical(DeviceX, DeviceY)` 双向映射，具体标定算法见 [`vision-fgo-cn.md`](../specs/vision-fgo-cn.md)。

---

## 三、 跨游戏通用内核与 `.epkg` 双层插件体系

### 3.1 通用核心与游戏解耦原则
- `crates/*` 与 `apps/*` 严禁硬编码任何单一游戏的业务逻辑或卡牌字段；
- `core-ledger` 采用完全游戏无关的通用资产模型（`account_profile_id / game_id / container_id / asset_id / locked / attrs_json`），确保后续接入明日方舟、碧蓝档案、崩坏：星穹铁道等其他游戏日常清理时**零核心数据库结构迁移**（详见 [`ledger-schema.md`](../specs/ledger-schema.md)）。

### 3.2 `.epkg` 插件演进与信任机制
- **统一契约、分阶段加载**：
  - 独立维护 `MIT / Apache-2.0` 双协议的 `ephemeris-plugin-sdk`，定义统一的 `EphemerisPlugin` 能力接口与 Host ABI；
  - **M1–M2 阶段**：官方 FGO 国服插件直接实现同契约 Rust Trait 静态链接，获得极速编译、断点调试与零跨边界心智负担；
  - **M3 起**：开启 `wasmtime` 动态热加载，支持将任意官方或社区插件打包为 **`.epkg`**（`manifest.toml` + `config.schema.json` + `pipelines/*.json` + `logic.wasm` + `assets/` + `signature.ed25519`）即插即用。
- **插件签名与开发者模式**：
  - 默认严格校验 `.epkg` 的 **Ed25519 数字签名**与最小权限声明，拒绝加载来源不明的未签名插件；
  - 客户端设置中内置显式 **「开发者模式」** 开关，开启后允许本地一键加载未签名 `.epkg` 供插件作者调试。
- 详细 IPC、`.epkg` 清单与 Wasm Host ABI 规范见 [`ipc-and-plugin-abi.md`](../specs/ipc-and-plugin-abi.md)。

---

## 四、 FGO 国服初版业务边界（V1 聚焦「现行所持 + 灵基保管室」）

首期官方插件族包含游戏底座 `game-fgo-cn` 及三大业务插件（`fgo-inventory-scanner`、`fgo-card-enhancer`、`fgo-card-seller`），明确 **V1 专注仓库与保管室资产治理**，礼物箱条件领取与友情池连续抽卡作为 V2 独立 `.epkg` 插件平滑接入：

### 4.1 视觉识别与双仓盘点（`fgo-inventory-scanner`）
- **中心无遮挡特征检索 + 四角独立 ROI**：动态识别 5~8 列网格，截取中心 45% 纯净卡面区匹配 Atlas Academy 国服特征库，四角独立识别锁定 `🔒`、满破金星 `★`、装备 `E`、等级 / 宝具等级（自动切至【宝具等级】视图）与灰显状态；
- **双仓强一致建账 + 国服千里眼 EX**：同时扫描【现行所持 + 灵基保管室】写入 `core-ledger`，并交叉比对日服未来 1 年 `eventBonus` 自动保护未来仍有活动加成的概念礼装；
- **B 服专项看门狗**：自动处理 Bilibili SDK 续期/实名提示、通信重试及小电视悬浮球压住滚动条时的自动移位。

### 4.2 两级安全自动化执行模型（低阶全自动 + 高阶显式二次确认）

为彻底贯彻 **“按卡施策、一切以安全为前提绝不越界”** 的最高原则，Ephemeris 将全部资产变更动作划分为两大执行等级：

| 执行等级 | 覆盖的 FGO 国服 V1 业务场景 | 执行触发方式与安全护栏 |
| :--- | :--- | :--- |
| **一级：低阶常规动作（全自动执行）** | • 从者常规喂种火升级（防溢出精算）+ 普通素材自动灵基再临<br/>• `1★~3★` 常规重复从者自动升宝至 `NP5`（友情池稀有从者永久跳过）<br/>• 低星 `1★~2★` 礼装选定底卡**立即自动上锁**、满破并批量喂入未锁低星礼装与礼装经验卡，搓满 `Lv.50/55` 小丸子后**保持锁定状态入库**（零解锁风险）<br/>• `3★` 常驻礼装自动满破；超出水位的 `3★` 普通礼装按策略一键分流（喂丸子或卖绿方）<br/>• 铜银种火与已满宝 `1★~3★` 溢出从者批量灵基变还 | 全自动执行；全程受 **置信度 `≥99.5%` 校验**、**拖拽途经保护卡自动降级单点** 与 **最终确认框缩略图 1:1 复核** 守护 |
| **二级：高阶不可逆动作（高亮待办 + 用户点击按钮二次确认后执行）** | • `4★/5★` 重复从者的 **宝具强化（升宝）**<br/>• `4★/5★` 概念礼装的 **同名满破**<br/>• `4★/5★` 满宝从者 / 溢出礼装的 **灵基变还（卖卡）**<br/>• **圣杯转临、传承结晶、金芙芙等稀缺高阶材料操作**（永不进入默认自动队列） | **绝不静默自动执行！**盘点后仅写入 `pending_high_tier_actions` 待办队列并在 Flutter 看板高亮标记（附卡面、数量与双仓依据），通过 Toast/Webhook 提醒；**必须由用户逐批审阅并显式点击二次确认按钮签发 `Quota Token` 后，引擎才执行对应指令**，并在游戏最终确认弹窗再次执行缩略图 1:1 复核 |

---

## 五、 “按卡施策 · Fail-Closed 绝不越界”全卡牌安全红线总表

系统在 `core-ledger` 与 `core-engine` 中固化 **Fail-Closed（默认拒绝/保护）安全准则**：**凡是未完成双仓对账、未获有效授权令牌、或单格视觉置信度 `< 99.5%` 的卡牌，一律视为受保护资产，物理阻断点击。**

| 卡牌分类 | 判定依据（双仓账本 + Atlas CN 数据） | 自动化等级与允许动作 | 严禁越界的硬红线（引擎层物理拦截） |
| :--- | :--- | :--- | :--- |
| **1. 任意已锁定卡牌 🔒** | 左上角 ROI 检测到锁图标 | 仅可作为强化/升宝/满破的“目标主卡”；成品小丸子锁定入库 | **底层 ABI 永久不提供“解锁”接口**；严禁变还或充当狗粮 |
| **2. 1★~3★ 种火 & 礼装经验卡** | `EXP` / `CE_EXP` 专属 ID 集合 | **一级全自动**：铜银种火变还；礼装经验卡自动喂丸子 | 礼装经验卡严禁进商店卖绿方；4★ 金种火默认保留（需显式开启才卖溢出） |
| **3. 1★~2★ 普通礼装** | 常驻友情池普通礼装 ID | **一级全自动**：底卡立即上锁后满破并搓 `Lv.50/55` 小丸子 | 自动跳过特殊纪念/剧情低星礼装；成品丸子保持锁定不自动喂 5★ |
| **4. 3★ 普通礼装** | 常驻 3★ 礼装 ID（排除特殊子类） | **一级全自动**：同名自动满破；余卡按开关分流喂丸子或卖绿方 | **命中国服千里眼未来 1 年活动加成的 3★ 礼装默认保护跳过** |
| **5. 1★~3★ 常规从者** | 友情池常规从者 | **一级全自动**：未满宝自动升至 `NP5`；双仓已确认锁定 `NP5` 后溢出 `Lv.1` 自动变还 | **硬编码永久保护友情池稀有从者**（安哥拉曼纽、莉莉、哈贝喵、织田信胜、玛丽·安宁等） |
| **6. 4★/5★ 卡池从者（未满宝 / 溢出）** | 圣晶石卡池从者（非活动赠送） | **二级显式二次确认**：未满宝标为“可升宝待办”；双仓已有 `≥1 锁定 NP5`（扣除保留复制人数 `M`）后标为“溢出可卖金方待办” | 未扫灵基保管室时配额恒为 `0`；**自动剔除活动赠送/巡灵 4★ 从者**（变还无金方块）；未经用户点击二次确认绝不执行 |
| **7. 4★ 概念礼装（未满破 / 溢出）** | 常驻或无未来加成礼装 | **二级显式二次确认**：可满破或超出双仓锁定满破水位 `N`（默认 1~2 张）的 `Lv.1` 散卡入待办清单 | **羁绊礼装、情人节回礼、纪念礼装及未来 1 年国服有活动加成的 4★ 礼装一律硬保护跳过** |
| **8. 5★ 概念礼装（高危级）** | 全部 5★ SSR 礼装（变还无金方块，仅 5 绿方） | **默认只读保护 + 二级显式确认**：仅在看板高亮“可满破/溢出待处理”；仅当用户对特定 Card ID 显式设白名单并点击二次确认后才放行 | 默认绝不自动卖或喂 |
| **9. 未知新卡 / 低置信度卡** | 特征匹配度 `< 99.5%` 或局部遮挡存疑 | **零动作跳过**，日志标黄提醒同步最新特征包 | 严禁点击；**处于拖拽路径内时强制触发拖拽降级单点** |

### 五道物理防越界护栏（Execution Guardrails）
1. **长按拖拽路径安全降级（Drag-to-Tap Fallback）**：拟拖拽矩形内但凡夹杂任何未锁定高星卡、特殊保护卡或未知低置信度卡，强制禁用该屏拖拽并降级为逐张精准单点；
2. **双仓对账强前置锁**：未在有效期内完成【现行所持 + 灵基保管室】双仓盘点前，一切从者与高星礼装配额恒为 `0`；
3. **一次性配额令牌（`Quota Token`）**：所有高阶操作均须由用户二次确认签发 `Card ID × 数量` 的一次性令牌，单次点击实时核销，归零即硬件级拒点；
4. **最终确认框缩略图 1:1 独立复核（Two-Stage Commit）**：弹出游戏最终确认弹窗后，独立扫描确认框内全部缩略图与核销清单做集合全等校验（`Expected == Actual`），偏差即刻 **`Panic Stop`** 熔断；
5. **SQLite 高清审计归档**：每次写入操作前强制保存确认框截图与令牌核销明细至本地 SQLite（按账号循环保留最近 500 条）。

---

## 六、 研发协作流与双通道特征包更新架构

### 6.1 跨平台研发与 CI/CD 协作流
- **Linux 宿主机（核心研发与回归）**：开发并单元测试全部跨平台 Rust 核心库（`core-vision`、`core-ledger`、`core-engine`、`core-plugin-host`、`ephemerisd`、`fgo-cn-asset-builder`），通过 `Driver::MockReplay` 跑通无模拟器全链路自动化回归测试；
- **GitHub Actions CI/CD**：自动执行 Linux 核心测试、编译并打包 Windows x64 `ephemerisd.exe` + Flutter 原生客户端安装包；
- **本地 Windows 真机联调**：开发者拉取 CI 产物在本地 Windows 机对接 MuMu 12、雷电 9 与 Android 手机完成实机验证。

### 6.2 零运维双通道特征包与千里眼热更新
- **远端自动管道（主通道）**：GitHub Actions 每日定时运行 `fgo-cn-asset-builder` 同步 Atlas Academy `CN/JP` 数据，构建增量特征包与千里眼保护表发布至 **GitHub Releases + 镜像 CDN**；客户端内置 **HTTP/SOCKS5 代理与镜像源切换**，确保国内网络稳定秒更；
- **本地离线兜底（副通道）**：用户也可随时在本机调用 `ephemeris-cli assets rebuild` 或直接运行 `fgo-cn-asset-builder` 拉取原始数据离线构建索引包，完全不依赖中心服务器存续。

---

## 七、 四阶段研发里程碑（先只读验证、后安全写入）

- **M1 (`v0.1.0-alpha`) — 守护进程底座、多开四通道 HAL 与 CI 闭环**：搭建 Rust Cargo Workspace + GitHub Actions（Linux 单测 + Windows 构建），实现 `ephemerisd` IPC / 共享内存纹理环、MuMu 12 `nemu_ipc` / 雷电 9 `WGC` / 手机 `Scrcpy` / `MockReplay`、`16:9` 视口标定及 Flutter 多开监控台实时预览。
- **M2 (`v0.2.0-alpha`) — 国服特征管道与多账号双仓纯只读盘点**：完成 `fgo-cn-asset-builder`（含千里眼表）与双通道更新器，通过官方 Trait 插件实现双仓全量只读翻页盘点并在 Flutter 资产看板可视化呈现，实测卡牌识别率 `≥ 99.9%`。
- **M3 (`v0.5.0-beta`) — 两级安全护栏、Cron 调度与 `.epkg` Wasm 沙箱**：落地 `core-ledger` 高阶待办与 `Quota Token` 状态机、拖拽安全降级、确认框 1:1 复核熔断、内置 Cron 定时巡检与托盘/Webhook 告警，启用 `wasmtime` `.epkg` 热加载与 Ed25519 验签（含开发者模式）。
- **M4 (`v1.0.0`) — FGO 国服初版全功能闭环交付**：完成低阶全自动（喂种火/再临/1~3★升宝/搓 Lv.50/55 小丸子/低星清仓）与高阶二次确认执行（4★/5★升宝/满破/溢出变还/高阶稀缺材料）实机压测与正式发版。
