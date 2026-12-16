# Ephemeris（星历）研发任务规划（TODO & Execution Backlog）

- **对应基线**：`spec-v1.1.0` · 当前工程版本：`v1.0.0-rc.25` · 功能追溯源：[feature.md](feature.md) · **已完成归档（45 项）**：[TODO-m.md](TODO-m.md)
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
  - **rc.21 实机结果（2026-12-15 21:39–21:57，rc.21 包，日志 `ephemerisd-20261215.log` + `filter_debug/1797342*` + 账本）**：
    - [x] 验收-3 灵基一览筛选通过：`thumb=395 kind_y=359 ready=true`，未滚动直接勾选「从者」并校验生效；从者阶段 `pages=68 items=342 matched=341 unknown=1`。
    - [ ] 验收-3 灵基保管室筛选失败（新根因，待修）：弹窗打开即列表顶（thumb=205，显示稀有度/职阶），拖动只停在 205 与 480 之间且 `kind_y=None`；4 轮后回退固定 `y=674` 采样到非按钮区，安全「取消」。之后未中止盘点，把保管室 300 张全明星 5★ 经验值卡扫了 20 页，因 `skip_materials` 全部过滤写了一条 `items=0` 的空快照（账本无垃圾行，但结论错误：用户保管室实际有 300 张从者位被占，实际从者数未知）。
      - 证据：`filter_debug/1797342805226_initial.png`（thumb 顶部）、`1797342806438_scroll_round1.png`（thumb≈480=列表底部，效果复选框区）；`live_preview/scan_1797342861681_*.png`。
      - 待查：保管室筛选弹窗与一览的行布局/位置是否不同；`find_filter_kind_row_y` 搜索区间 `[y1+40, y1+330]` 在保管室是否覆盖不到「种类」行；中部 thumb 位置（≈340）为何只能落到 205/480 两端（拖动距离过大，一步跨过整个列表）。
    - [ ] 识别（验收-1）本次 unknown：从者 1/342、礼装 846 中 1、纹章 13/250、保管室礼装 280 中 1 → 合计 16/1718 = **0.93%**（rc.18 为 5.4%）；剩余集中在指令纹章（13/250 = 5.2%，置信度 0.47–0.90）。本次从者阶段用了筛选（仅从者），数据可比性见下条。
    - [x] 锁定疑点已由本人解释：未锁从者通常是超出「本尊+4」的溢出卡（待卖），从者 342 全锁可以正常；不再视为缺陷。重复统计/按需加锁/脚本编辑器已记入 `feature.md`「[提议] rc.21 实测衍生特性」节，排在修复之后。
    - [x] 保管室从者阶段复核：`live_preview/scan_1797342861681_19.png` 显示保管室 300/300 全是 5★ 经验值卡（「新!」Lv1/1），故 `items=0` 很可能正确（无从者）；但只扫到 33%（20 页）就因同卡重复被去重判为到底，结论未完全覆盖，筛选生效后才能确定。
  - **rc.22 修复（本人 2026-12-15 要求「问题先修」）**：
    - [x] 根因（adb 只读复现 + 截图 `_r22_k1..k12.png`）：保管室弹窗打开在列表顶（thumb≈205，显示稀有度/职阶），滑块拖动只会落到两端（205/480）；「种类」行在中间（thumb≈376–392），一步即跨过。直接拖滑块时还有 ~17px 回弹，无稳定映射。
    - [x] 筛选滚动改为「弹窗内容区每轮 250px 拖动（实测内容位移 ≈190px、无惯性）+ 每轮重新定位」；最多 12 轮；滑块不动视为到底，反向一次。
    - [x] `find_filter_kind_row_y` 不改：新帧（`种类` y=583/395）与旧帧均正确命中，职阶/副属性等行不误判。
    - [x] 筛选 fail-closed：要求筛选但画面不是仓库、弹窗打不开、找不到「种类」行、按钮采样失败、勾选后校验不符 → 点「取消」并 `bail!`，批量盘点整段中止（`server.rs` 批量循环遇 `Err` 即停，不写快照）。
    - [x] CI 验证：main `bec24ec` Linux Core 49569246000 / Windows 49569246114 均 success；注解 tag `v1.0.0-rc.22` 已推，Release run 49572538456 success；GitHub Releases `v1.0.0-rc.22` 已发布（非 draft，2026-12-15T15:18:01Z）：`ephemeris-v1.0.0-rc.22-windows-x64.zip`（51,137,597 bytes）+ `.sha256`。
    - [x] 实机复验 rc.22（2026-12-15 23:41–23:45，本人只跑 2 个从者阶段）：灵基一览从者 `items=342 matched=341 unknown=1`；保管室筛选第 9 轮定位到「种类」行（thumb=379, kind_y=551）并勾选校验通过。
    - [ ] 新缺陷（rc.23 修）：保管室实际 0 个从者，筛选后游戏显示「没有符合设定条件的对象。」，扫描把空背景切成 `7x3` 网格，写入 36 条垃圾记录（快照 `01a27a61-…`，33 条 `__unknown__`、3 条误认「源赖光」置信度 0.996 margin 0.189）。截图 `live_preview/scan_1797349524484_4.png`。
      - rc.23 改动：`core-vision::is_empty_list_notice`（暗灰面板 + 一行白字；114 张历史帧仅此 1 张命中）+ 扫描首帧命中即按 0 件记录、不切格；含合成帧单测。
      - rc.23 发布：main `1203c38` Linux Core 49582961725 / Windows 49582961661 success；tag `v1.0.0-rc.23` Release run 49584354939 success；GitHub Releases 已发布（非 draft，2026-12-15T16:10:57Z）`ephemeris-v1.0.0-rc.23-windows-x64.zip`（51,139,068 bytes）+ `.sha256`。
      - [ ] 本人实机复验 rc.23：保管室从者阶段应记 0 件且不写垃圾行；从「游戏公告」页启动验证任意页面导航。
      - [x] 安全遗留（阻塞 FEAT-FGO-16 加锁，已于 2026-12-16 补齐）：在 `core-vision::roi` 新增 `check_card_frame_presence`（校验内部纹理梯度/强边比例/动态范围/外框边界），并在 `live_runner` 特征检索前拦截空背景/渐变光晕/空提示面板（实测 `02_second_archive.png` 暗卡 10/10、`05_inventory.png` 12/12 零误杀，平背景与光晕空槽 100% 拦截）；同时新增 `detect_unified_lock_mode_active` 与 `WRITE_MODE_MAX_UNLOCKED_LOCK_SCORE = 0.35`。
      - [x] **阶段二新特性落地（2026-12-16，待实机复验）**：
        - [x] `FEAT-FGO-15` 重复数量统计（只读）：`core-ledger::compute_duplicate_stats` + `ledger.duplicate_stats` RPC + UTF-8 BOM CSV/JSON 导出 + `ephemeris-cli duplicates` + Flutter「资产图鉴 → 重复统计 & 加锁」对账看板（含持有/锁定/未锁/需保留/可加锁/可售出/异常 `持有<保留且0锁定` 与 1:1 对账校验）。
        - [x] `FEAT-FGO-16` 按需加锁（只加锁绝不解锁）：`ephemerisd::auto_lock`（5 层 Fail-Closed 护栏：卡框存在 + `lock_score < 0.35` 只锁不解 + `0.995/0.015` 严格写门禁 + 配额扣减 + 默认 Dry-Run 与执行前后截图/SQLite 审计留证）+ `inventory.auto_lock` RPC + `ephemeris-cli auto-lock` + Flutter Dry-Run/二次确认触发；含 `MockReplay` 完整单测。
        - [x] `FEAT-CORE-07` 自动化任务脚本与客户端编辑器：设计规格 [automation-script-spec.md](docs/specs/automation-script-spec.md) + `core-engine::script`（`ephemeris.script.v1` 声明式步骤、静态安全护栏校验、3 套内置 FGO 国服脚本）+ `ephemerisd::script_runner`（`~/.ephemeris/scripts/` CRUD + Dry-Run 预览 + 实机执行）+ `script.*` RPC + `ephemeris-cli script` + Flutter「任务脚本」可视化步骤/JSON 双向编辑器。
      - [x] **V1 全功能闭环补齐（2026-12-16，进入统一实机调试阶段）**：
        - [x] `FEAT-CORE-03` 多账号与设备档案管理：`account.{list,upsert,delete}` RPC + `ephemeris-cli account` + Flutter 顶部栏账号切换器与多账号管理弹窗（账本、策略、待办、审计日志全链路物理隔离）。
        - [x] `FEAT-CORE-04` 后台 Cron 定时调度引擎：`EphemerisDaemon::run` 内置 30 秒周期调度循环（支持 `fgo-inventory-scanner` / `fgo-maintenance-planner` / `script:<id>` 任务链、自动更新 `last_run_at/last_status/next_run_at`）+ `cron.{delete,trigger_now}` RPC + Flutter 定时面板立即执行/删除/脚本选择。
        - [x] `FEAT-CORE-05` 桌面 Toast 与 Webhook 告警中心：`~/.ephemeris/notify_config.json` 持久化 + `notify.{get_config,save_config,test}` RPC + `ephemeris-cli notify-test` + 自动接入急停熔断、新增高阶待办与定时巡检事件 + Flutter 通知配置与测试面板。
        - [x] `FEAT-FGO-04..14` + `FEAT-UI-03` 低/高阶维护计划实装：`ephemerisd::fgo_planner` 接入 `fgo-card-enhancer` 与 `fgo-card-seller`（强制 `FEAT-SAFE-03` 24h 双仓新鲜度门禁 + 自动合并 `retention_policies` 5★白名单/保留数 + 去重入队 `pending_high_tier_actions`）+ `fgo.plan_maintenance` RPC + `ephemeris-cli plan` + 任务脚本 `plan_maintenance` 步骤 + Flutter「高阶审阅」一键生成/预览/签发 `QuotaToken`。
        - [x] `FEAT-UI-04` / `FEAT-PLUG-01` / `FEAT-FGO-01` 插件策略持久化与扩展管理：`plugin.{get_config,save_config}` 持久化至 SQLite + Flutter「插件配置」全面接通 `fgo-card-seller`/`fgo-card-enhancer` 双向读写、`.epkg` 插件热加载与特征包代理同步。
        - [x] `FEAT-FGO-02` 盘点中段弹窗看门狗：`scan_inventory_with_driver` 新增连续 2 帧确认的盘点中途非仓库/弹窗中断守卫（防误杀过渡帧，持续中断时 fail-closed 中止且不写残缺快照，含 `MockReplay` 单测）。
      - [x] 垃圾快照已删除（本人 2026-12-16 同意）：`01a27a61-4508-706d-b13a-1652160bdea7`（保管室从者，36 条 assets）已从 `warehouse_snapshots`/`assets` 删除；删除前用 SQLite backup API 备份到 `~/.ephemeris/backup-before-delete-20261216-001616.db`。
    - **rc.23 实机结果（2026-12-16 00:30–00:44，本人从「灵基保管室」页启动、全 5 阶段，日志 `ephemerisd-20261216.log` + 账本）**：
      - [x] 空筛选结果按 0 件记录：保管室从者阶段筛选勾选通过（`thumb=379 kind_y=551`，打开即命中、0 轮滚动）后命中「没有符合设定条件的对象。」，`pages=0 items=0 unknown=0`，账本无垃圾行（快照 `01a27a95-b2cd-…`）。
      - [x] 识别与 rc.21 全量一致：从者 342 / 礼装 846 / 纹章 250 / 保管室礼装 280，共 1718 格的 `asset_id`、`rarity` 逐格相同；`__unknown__` 16/1718 = 0.93%（从者 1、礼装 1、纹章 13、保管室礼装 1）。至此与 rc.21 两轮一致。
      - [x] 导航：从保管室出发 3 步到位（关闭 → 编制菜单 → 灵基一览）；阶段间切换页签均一次成功；全程 0 条 WARN/ERROR。
      - [x] 纹章末页 5 个未识别的成因（已更正，非取格错位）：离线用 `ephemeris-cli inspect` 复现末页 `p50.png`，行边界落在卡片上（y=476/776，高 270），但末行只有 1 张卡，`r1c1/r1c4/r1c5` 是**空背景**；分割器不判断格内有无卡面，把空格当卡片送去识别 → 记为 `__unknown__`（置信度 0.46–0.64）。与 rc.22 空列表误认同一类问题（缺「格内确有卡面」判定）。
      - [x] 纹章另 8 个未识别的成因：8 张卡带「刻印中」角标（盖住卡面右下角），特征匹配得分 0.72–0.86，低于分类内门限 0.900（余量 0.28–0.52 充足）。证据 `~/.ephemeris/_cc_unk.png`、`~/.ephemeris/_cc_pages/`、`_cc_inspect.json`。
  - **[进行中] 纹章 13 个未识别排查（本人 2026-12-16 要求「查一下原因，修掉」）**：
    - 目标：查明 rc.23 快照 `01a27a95-8374-…` 中 13 个 `__unknown__` 的成因并修复；不放宽 `FEAT-SAFE-02` 阈值。
    - [x] 账本邻格取证：索引 107/113/125/158/159/193/232/233（8 个，置信度 0.72–0.86）左右相邻格全部以置信度 1.00 命中，故非取格错位，应为卡面与特征库不匹配（图鉴缺卡或特征不全，待核对特征包）。
    - [x] 两类成因已查清（离线用 `ephemeris-cli inspect` 对 60 张 adb 截图逐格复现，与实机结果一致）：
      - A.（已更正，此前「刻印中角标」判断有误）**特征库忽略透明通道**：Atlas 指令纹章 PNG 为 RGBA，25%–58% 像素完全透明且 RGB≈黑；旧特征库把透明区当黑色，游戏内同一位置是蓝灰卡底（实测均值 RGB 83/113/138）。勋章型纹章与其图鉴图相似度只有 0.73–0.86（余量 0.08–0.52），低于页签内门限 0.9。受影响的是「利维坦」「白色器物的令印」「恋人们的圣骸布」「星之海的航海证」「胜利的兵装」「高跟鞋公主」等（离线复算与实卡 top-1 一致）。
      - B. 末页空格（5 格）：最后一行只有 1 张卡，其余格是纯背景；现有「空格跳过」判定 `is_empty_fgo_grid_slot` 要求三通道标准差最大值 < 20，实测空格为 20.5–34.9，未通过 → 空格被送去识别并记为 `__unknown__`。
    - [x] 修复 A（pack.rs）：`build_ephpack` 对 `cc:` 图标先用 `flatten_alpha_over(COMMAND_CODE_BACKDROP_RGB=[83,113,138])` 合成到卡底再取特征；含单测。离线验证（Python 复刻同一算法）：50 页 540 格，原 517 个命中零变化，原 23 个未知中 22 个在原门槛下命中（0.91–0.98），1 个（「纹章：死尸」靠「纹章：人类」，余量 0.118<0.13）保持未知。
    - [x] 修复 B（live_runner.rs）：`is_empty_fgo_grid_slot` 的 max_std 阈值 20→40（真实卡最低 43.8），其余条件不变；加单测 `empty_grid_slot_detection_tolerates_background_texture_but_not_cards`。
    - [x] rc.24 CI（main `cb0b887`）：Linux Core 49713108548 / Windows 49713108353 均 success（前两次因测试代码 clippy 失败：`chunks_exact_mut` 常量块、`items_after_test_module`、`is_multiple_of`、`useless_vec`，已修）。
    - [x] 本人决定（2026-12-16）：**先提交推送、不打 tag**（rc.24 修复已随 main 推送至 `1bb3103`，CI 绿）。远程 main 上 `3bb37a7`/`ee93720`/`c0128c7`（作者 Ephemeris Architect，约 9000 行：auto_lock 加锁写操作、脚本引擎、多账号、Cron）尚未确认来源，所以暂不发版；待本人决定是否发 tag。
    - [ ] 发版后：下载 rc.24 包，用 `ephemeris-cli inspect` 对 `~/.ephemeris/_cc_pages` 60 张复跑，要求 22 个原未知格命中、517 个原命中零变化；再请本人实机复验（从「游戏公告」页启动）。
      - [ ] 礼装 `ce:9404470` 锁定态两轮不一致（rc.21 未锁、rc.23 锁定）：索引 672，余量 0.29/0.22；原因未查。
      - [ ] 任意页面启动：本次仍从仓库类页面（保管室）出发，从「游戏公告」页启动的连发公告关闭仍未实测。
      - [ ] 3 轮一致性：已 2 轮（rc.21、rc.23）逐格一致；还差 1 轮。
    - [ ] 任意页面启动仍未实测：rc.21/rc.22/rc.23 三次实测都未从「游戏公告」页开始。
    - **[进行中] rc.24 实机复验「任意页面启动」失败（本人 2026-12-16 13:18 反馈「在公告页面循环了3次后停止了」）**：
      - 现象（`logs/ephemerisd-20261216.log` 13:18:35–13:18:46，rc.24 dev 包 `ephemeris-dev-9fd97a5-windows-x64`）：步进 #1 ModalWithTopRightClose 关 X → #2 SubPageWithBackButton 点左上返回 → #3 FormationMenu 点「灵基一览」→ #4 Modal → #5 SubPage → #6 Modal → #7 SubPage → #8 Modal → #9 SubPage（back 4/4）→ #10 Modal（X 5/8）→ #11 SubPage 返回预算耗尽 `连续返回 4 次后仍未到达编制/主界面，停止导航（不扫描）`；fail-closed 生效未写账本。Modal ↔ SubPage 乒乓球 3 轮。
      - 根因已定位（本机 adb 只读逐步复现 + `ephemeris-cli inspect`；帧存 `~/.ephemeris/_nav_dbg/`）：实机主界面左上「通知」胶囊与「关闭/返回」几何相同（白底+深色菱形箭头），`has_top_left_back` 命中；而 `has_bottom_right_menu` 里「右下胶囊下方 `(1780,1028)` 亮度 < 175」的探针在实机主界面恒为 177.2（主界面背景/横幅在变；编制菜单 153.4、仓库 107），于是主界面被稳定判为 `SubPageWithBackButton`、永远到不了 `HubWithMenuButton`。导航遂点 (140,58)=「通知」→ 打开游戏公告（ModalWithTopRightClose）→ 点右上 X 关闭 → 回主界面 → 再次被判 SubPage → 再点「通知」… 即 Modal ↔ SubPage 循环，4 次返回预算耗尽后 fail-closed 停止。
      - 连带潜伏缺陷：`MenuDockOpen` 的检测嵌在 `if has_bottom_right_menu` 内，菜单展开时右下胶囊变成「关闭」并上移、原三探针不亮 → dock 永远检不出（实机 dock 帧也被判成 SubPage）；即使主界面修好，点「菜单」弹出底栏后下一步仍会去点「通知」再循环。
      - 修复（rc.25，`crates/core-vision/src/roi.rs`）：① hub 判定去掉「下方亮度」探针，改为要求胶囊内有深色标签文字（`x 1700..1861, y 945..1006` 内 luma<110 像素 ≥400；实机主界面/编制菜单 1958，公告白页 0）；② 新增独立的 dock 检测（`y 770..930` 白色菱格列投影 ≥5 个 150–300px 宽的白块且含 `x≈457` 的「编队」块 → `MenuDockOpen{formation_x, formation_y:894}`），实机点 (457,894) 落在「编队」进入编制菜单已实测。单测 `classifies_fgo_ui_screen_states` 的 Hub/MenuDock 段按实机几何重写（含空白胶囊、<5 块的反正例）。离线回归：177 帧（nav_dbg + live_preview + audit_snapshots + filter_debug + _cc_pages）中 hub 判定翻转的恰好是 27 张实机主界面帧（0 误报），dock 命中仅 1 张实机 dock 帧。待 rc.25 发版后实机复验。
      - [x] 版本 `1.0.0-rc.25`（`Cargo.toml` + `Cargo.lock`）、`CHANGELOG.md` rc.25 条目、单测更新；已推送 main `4f19f64`（含远端 `d2daeb8` 之后）。CI（代码提交 `4f19f64`）：Linux Core 49736920388 success / Windows 49736920516 success（文档提交 `ddbd5a4` 的 Linux Core 49737319524 success）。未打 tag（沿用 2026-12-16 本人「先提交推送、不打 tag」决定；需发版时另行告知）。
      - [ ] rc.25 发版后实机复验：从主界面（或公告页）点击开始盘点，应走 主界面→菜单→编队→灵基一览 并完成盘点；顺便复验从公告页 → 关公告/进编制 → 灵基一览。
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
