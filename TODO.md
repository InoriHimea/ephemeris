# Ephemeris（星历）研发任务规划（TODO & Execution Backlog）

- **对应基线**：`spec-v1.1.0` · 当前工程版本：`v1.0.0-rc.21` · 功能追溯源：[feature.md](feature.md) · **已完成归档（45 项）**：[TODO-m.md](TODO-m.md)
- **当前状态**：Phase 0 及 M1–M4 的全部跨平台 Rust 核心引擎、安全护栏、Wasmtime `.epkg` 沙箱、FGO 国服 4 大官方插件、Flutter Desktop Windows 控制台、CI 流水线及文档均已完成并通过 `MockReplay` 全量单测/对抗测试/并发 Dry-Run 压测（已移入 [TODO-m.md](TODO-m.md)）。
- **以下为仅依赖物理 Windows 宿主机 / 真实游戏账号环境的实机验收门禁，以及 V2 远期扩展待办**：

---

## [进行中] rc.18 本机实测反馈三项修复：识别 95%→目标、任意页面发起盘点、筛选动作（2026-12-15）

- **原始目标**：针对 `v1.0.0-rc.18` 本机实测反馈修复三件事，使盘点可在任意页面一键启动且识别稳定。
  - **用户原话要点**：识别约 95% 成功、约 5% 失败；必须手动进到管理仓库（仓库界面）才能开始执行，不能从任意页面开始执行盘点；筛选功能仍没有正常动作处理。
  - **验收标准**：
    - [ ] 验收-1 识别：在实机全仓盘点中 `__unknown__`/失败格占比由约 5% 降至可解释（剩余失败均有截图+原因归档）；连续 3 次全仓盘点结果一致。
    - [ ] 验收-2 任意页面启动：从游戏内任意界面（主界面/菜单/其他列表页）点击「开始盘点」，程序自动导航至强化 → 从者/礼装一览 → 现行所持/保管室并完成盘点，全程无需手动操作。
    - [ ] 验收-3 筛选：客户端「筛选」打开游戏内筛选弹窗后，各筛选按钮与滚动条动作真实生效，盘点按筛选结果执行。
  - **授权边界**：只读盘点导航/点击均为非写入操作；不改安全护栏阈值（`FEAT-SAFE-02`）放松判定；不发版，除非本人另行要求。
  - **状态**：进行中（2026-12-15 开始）；已同步至 `v1.0.0-rc.19`（本机运行的是 rc.19 发行包，本地仓库原落后 1 提交）。
  - **已取证根因**（`~/.ephemeris/logs/ephemerisd-20261215.log` + `live_preview` / `audit_snapshots` 截图，15:17 实测停在「游戏公告」页）：
    - 验收-2 导航：公告页关闭键是右上 `X`，rc.19 误判为 `SubPageWithBackButton` 并点左上 (140,58)；下一帧判为 `Unknown` 后直接放弃，无后续导航动作。
    - 连带缺陷：导航放弃后未中止盘点，在公告页识别出 `7x2` 网格、连续翻页，并把 116 条 `__unknown__` 写入账本（`matched=0 unknown=26/45/45`）。
    - 验收-3 筛选：`14:07:22 种类行采样 thumb=356 kind_y=798 从者=None rgb=(44,48,42)` → 「种类按钮颜色未全部匹配白/蓝，安全取消」；即行定位落到非按钮区后直接取消，未重试。
  - **rc.20 已含改动**（本机无法编译，仅过 `cargo fmt --check`；编译/clippy/测试交由 GitHub Actions）：
    - [x] `core-vision/src/roi.rs`：新增 `ModalWithTopRightClose` 状态（右上角 `X` 关闭框，实测公告页两角 `(12,38,51)` / 仓库页 `>145`），含正反例合成帧单测。
    - [x] `ephemerisd/src/live_runner.rs` 导航：返回 `NavOutcome{Ready,ReadyEmpty,NotReached}`；弹层关闭分支（最多 3 次）；`Unknown` 先复核 3 次再判定；步数 12→20；`NotReached` 时盘点报错中止（不扫描、不写账本，会话进入 `FAILED`）。
    - [x] `ephemerisd/src/live_runner.rs` 筛选：种类行未就绪时确定性重试 3 轮（交替滚动）、重试期间不回退固定 `y=674`；失败自动存 `~/.ephemeris/filter_debug/`（PNG+TXT，保留最近 12 组）。
    - [x] 版本 `1.0.0-rc.20`（`Cargo.toml` + `Cargo.lock`）、`CHANGELOG.md` rc.20 条目。
  - **rc.20 实机结果（2026-12-15 17:10–17:13，日志 + `filter_debug` 截图 + adb 只读复现）**：
    - [x] fail-closed 生效：17:10:58 从子界面启动，导航循环 9 步后正确中止，**未写账本**（rc.19 曾写入 116 条垃圾 `__unknown__`）。
    - [x] 识别：17:12 盘点第 1–9 页全部 `命中=12/6 未知=0`（rc.18 同类数据 unknown 5.4%）；仍需整库重扫验证整体比率。
    - [ ] 导航循环（已在 rc.21 修）：公告连发多张，rc.20 的 X 预算仅 3 次且中间夹返回点击，`SubPage ↔ Modal` 乒乓后超限。
    - [ ] 筛选（已在 rc.21 修，待实机验）：弹窗打开时「种类」行本已可见（thumb≈346，y 320–400），rc.20 无条件拖 thumb 把它推出视野；且 `find_filter_kind_row_y` 会把其他 3 按钮行误认为种类行。实测 thumb→内容映射：156=列表顶（稀有度/职阶）、346=种类、446=效果复选框区。
  - **rc.21 已含改动**：导航 X 关闭预算 3→8 且期间不点返回，步数 20→24；筛选改为「先检测，已就绪不滚动；否则按 thumb 目标 340（0.83 衰减补偿）最多 4 轮」；`find_filter_kind_row_y` 增加「下方紧跟双按钮行（宝具/持有技能）」判别（6 帧实测零误判）并补单测；删除失效常量；修复 `modal_norm` 不再读取的赋值。版本 `1.0.0-rc.21`。
  - **rc.21 发布**：main `e60b17a` 两套 CI（Linux Core 49525085883 / Windows 49525086036）success；tag `v1.0.0-rc.21` Release run 49526663157 success；GitHub Releases 已发布 `ephemeris-v1.0.0-rc.21-windows-x64.zip`（51,137,714 bytes）+ `.sha256`。过程中 CI 抓到并已修复一处 clippy（`chunks_exact_to_as_chunks`，测试代码）。
  - **待本人实机验 rc.21**：[ ] 从公告/子页面发起盘点能自动关多张公告并进入仓库；[ ] 筛选打开后「种类」行直接命中并勾选「仅从者」；[ ] 整库重扫统计 `__unknown__` 比率（对比 rc.18 的 5.4%）。若仍失败，取 `~/.ephemeris/filter_debug/` 与日志 `[filter]`/`[nav]` 行。
  - **环境备忘**：本机未装 Visual Studio C++ Build Tools（无 MSVC `link.exe`），`target/` 无历史产物，`rc.19` 包由 CI 构建；已将 stable 由 1.95.0 更新到 1.100.1（`rc.19` 要求 rustc 1.97）。本人选择**不在本机安装构建组件**，改走 CI 验证。
  - **发布步骤**（用户确认「推送到 CI 构建」）：先推 `main` 并确认 `Run Windows Clippy & workspace tests` 变绿，再单独推注解 tag `v1.0.0-rc.20` 触发 Release。
  - **剩余未完成**：
    - [x] CI 验证（main `acd4ac1`）：Linux `CI - Linux Core` 与 Windows `CI - Windows x64 Build & Release`（含 `Run Windows Clippy & workspace tests`）均 success；GitHub Actions run 49497198318 / 49497198352。
    - [x] `v1.0.0-rc.20` 注解 tag 已推，Release CI `CI - Windows x64 Build & Release` run 49498560889 success；GitHub Releases `v1.0.0-rc.20` 已发布（非 draft，2026-12-15T08:40:06Z）：`ephemeris-v1.0.0-rc.20-windows-x64.zip`（51,140,082 bytes）+ `.sha256`。
    - [ ] 验收-2 实机：从「游戏公告」/主界面/子页面点击盘点，确认自动关闭弹层并导航进仓库（需本人用 rc.20 包实测）。
    - [ ] 验收-3 实机：筛选仍未做坐标校准；rc.20 实测若仍失败，取 `~/.ephemeris/filter_debug/` 文件定位（探针位置错还是阈值错）。
    - [ ] 验收-1 识别：**已做离线归类（2026-12-15，rc.18 导出 `acc-main_1797314864790.json`，1469 条 / unknown 80 = 5.4%）**：
      - 按页签：指令纹章 46/276（16.7%）、从者 21/359（5.8%）、礼装 13/834（1.6%）。
      - 按置信度分桶（unknown 的 confidence）：`0`（无匹配）8 条、`<0.865` 21 条、`0.865–0.900` 8 条、`0.900–0.950` 41 条、`≥0.978` 2 条 → **51/80 落在 rc.19 新增的分类限定门限区间（`0.900–0.950` / `0.865–0.900`）内，可能已被 rc.19 恢复**（rc.19 加了 tab 内分类限定 `svt:/exp:/fou:`、`ce:`、`cc:` 与 scoped gate）。
      - 从者页签首行（index 0..7）是 8 张 5★「经验值」种火卡（见 `live_preview/scan_1797314226643_71.png`），`confidence=0`，与 `exp:` 分类仅有 5 条目录记录、卡面几乎相同导致 margin 不足有关；礼装 805–814 连续 8 条 `0.93` 为一簇同分。
      - 待做：用 rc.20 重扫一遍导出，统计 `__unknown__` 是否随 rc.19 门限下降，再决定是否要补种火/纹章特征。**不得放宽 `FEAT-SAFE-02` 的 0.995/0.015 阈值**。
    - [ ] rc.21 候选：扫描循环中段守卫（B 服 SDK 弹窗盘点中途出现时中止，而不是继续滑）。此项刻意未在 rc.20 加入，避免误杀过渡帧。
    - [ ] 文档断层（既存）：`CHANGELOG.md` 自 rc.10 起至 rc.19 无条目，rc.20 条目紧跟 rc.9；暂不回填。
  - **证据**：见 [TODO-m.md](TODO-m.md) 同名节（完成后移入）。

## 待本地 Windows 实机执行的验收门禁（Hardware / Live-Device Gates）

- [ ] **T1-15** `[Windows/CI]` **M1 实机验收**：推仓触发 GitHub Actions Windows Runner 构建产物后，在本地 Windows 机同时连接 MuMu 12、雷电 9 与 Android 手机，实测低延迟 GPU 实时预览（CPU `< 2%`）、`16:9` 宽屏去蓝边标定、关闭 GUI 守护进程不中断及全局 `F12` 急停
- [ ] **T2-15** `[Windows/CI]` **M2 实机精度验收**：采集真实 FGO 国服双仓（现行所持 + 灵基保管室）截图回归集，验证实机只读盘点卡牌 ID 与状态综合识别准确率 `≥ 99.9%`
- [ ] **T4-08** `[Windows/CI]` **M4 实机 Dry-Run 与小批量压测**：Linux 侧 4 通道并发（`16:9` / `20:9` / `21:9`）`MockReplay` Dry-Run 压测已通过（[dry_run_stress.rs](crates/core-engine/tests/dry_run_stress.rs)）；待在本地 Windows 机用真实账号跑通 Dry-Run（停在最终确认框不点确定）与小批量实机联调后正式打上 `v1.0.0` Git Tag

---

## Post-V1 / V2 远期扩展待办（暂不阻塞 V1）

- [ ] **T5-01** `[V2]` FGO 扩展插件：`fgo-present-box`（礼物箱条件领取）与 `fgo-fp-gacha`（友情池连续抽卡 ➔ 满仓自动搓丸子/卖卡流水线） `[FEAT-V2-01]`
- [ ] **T5-02** `[V2]` FGO 扩展插件：无限池自动抽箱与周回战斗辅助 `[FEAT-V2-02]`
- [ ] **T5-03** `[V2]` 接入第二款长线手游底座与日常维护 `.epkg` 插件族（验证多游戏并发日常维护生态闭环） `[FEAT-V2-03]`
