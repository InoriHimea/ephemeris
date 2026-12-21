# Ephemeris（星历）研发任务规划（TODO & Unified Test Checklist）

- **对应基线**：`spec-v1.1.0` · **当前工程版本**：`v1.0.0-rc.42`（`2026-12-21`）· **活跃规格与红线**：[feature.md](feature.md) · **功能月度归档**：[feature-m.md](feature-m.md) · **任务月度归档**：[TODO-m.md](TODO-m.md)（最新分区：[2026-12](docs/archive/todo/2026-12.md)）
- **当前阶段**：**全部 V1 + V2 功能与特性代码开发已收口**（21 个 Rust crate 全量 `fmt` / `clippy -D warnings` / `cargo test --workspace` 与 15 个 Flutter Dart 文件校验全绿，CI 自动产出 Windows x64 包并归档至 Google Drive），正式进入**统一实机测试与验收阶段**。

---

## 一、核心平台与多开实机验收门禁（M1–M4 Hardware Gates）

- [ ] **T1-15** `[Windows/实机]` **M1 多端连接、预览与急停验收**：
  - 同时连接 MuMu 12、雷电 9 与 Android 手机（USB / Wi-Fi 无线 ADB），验证 `16:9` 宽屏去蓝边标定、低延迟 GPU 实时预览（CPU `< 2%`）。
  - 验证客户端退出弹窗选择「保留守护进程后台驻留 / 连同终止相关进程」与「进程管理」页状态控制。
  - 验证全局 `F12` 急停热键 `< 50ms` 冻结会话并撤销活跃 `Quota Token`。
- [ ] **T2-15** `[Windows/实机]` **M2 FGO 全仓盘点精度、任意页启动与连续 3 轮一致性验收**：
  - 从「游戏公告」页及主界面直接发起全 5 阶段盘点（现行所持从者/礼装/纹章 + 灵基保管室从者/礼装），验证自动关闭多张公告、展开底栏进入仓库、筛选「仅从者」生效、空筛选 0 件不写垃圾行。
  - 重扫替换 `rc.25` 及更早含误锁数据的旧快照，验证 3★ 礼装 / 3★ 纹章真实未锁分布与从者全锁；综合识别准确率 `≥ 99.9%`，补齐连续第 3 轮全仓一致性对照。
- [ ] **T4-08** `[Windows/实机]` **M4 写入护栏 Dry-Run 与小批量实机联调**：
  - 验证 `fgo-card-enhancer` / `fgo-card-seller` 维护计划核算（24h 双仓新鲜度门禁 + 5★ 白名单 + 高阶审阅签发 `Quota Token`）、Dry-Run 停在最终确认框绝不点确定，以及小批量实机联调（确认框 1:1 缩略图独立复核 + 审计截图回放）。
  - 验证多账号档案切换（`FEAT-CORE-03`）、后台 Cron 定时巡检（`FEAT-CORE-04`）、Toast / Webhook 告警测试（`FEAT-CORE-05`）与任务脚本编辑器执行（`FEAT-CORE-07`）。

---

## 二、FGO 专项与 V2 扩展插件统一测试（`rc.34–rc.35`）

- [ ] **RC36-01** **rc.36 首次盘点即失败：`auto-navigation did not reach the target warehouse screen (inventory/servant)`（2026-12-18，rc.37 已修，待实机验收）**
  - 目标：MuMu 12 上点「实时截图识别」应能自动导航到灵基一览并出结果，而不是开局即 FAILED。
  - 根因（已实测）：MuMu 把每个游戏放在独立虚拟显示屏（Android display：0=桌面、2=FGO `com.bilibili.fatego`、3 与 5=MementoMori），而 `open_live_driver` 固定 `display_id: 0`，`nemu_ipc` 截图/触控与 ADB 默认截图/点击都只作用于桌面，识别器因此恒为 `Unknown`。
  - 证据：`ephemeris-cli capture --device mumu12://0` 抓到 1600x900 安卓桌面；逻辑 display 2 → 物理 `…8545` 抓到 FGO 主界面；日志 15:54 导航 #1–#4 均 `Unknown`。注意逻辑屏号与物理屏号**不是同一编号**（逻辑 2 ↔ mumuscreen001），必须查 `dumpsys display`。
  - 同源 bug：多屏下 `adb exec-out screencap -p` 先输出 `[Warning] Multiple displays…` 污染 PNG，导致 `Invalid PNG signature`。
  - 修复（rc.37）：`core-hal::app_display` + `MuMu12Driver::bind_app_display`，按游戏前台包名选屏，截图 `screencap -d <物理屏>`、点击 `input -d <逻辑屏>`、长按拖拽 `input -d motionevent`；`mm` 用 MementoMori 提示；`EPHEMERIS_MUMU_DISPLAY=off|<id>` 可关闭/强制。
  - rc.37 实测（2026-12-18 17:11 日志）：自动导航 `HubWithMenuButton → MenuDockOpen → FormationMenu → Inventory` 成功，从者盘点完成 `pages=9 items=48 matched=48 unknown=0`，说明识别/导航问题已解决；但速度退化，见 `PERF-01`（rc.38 修复）。
  - 验收（待你实测）：① 守护进程日志/识别结果的 `transport` 应为 `mumu12_adb_display2 (FGO on com.bilibili.fatego)`；② 点「实时截图识别」帧内是 FGO 而非桌面；③ 自动导航到灵基一览并出结果。游戏放主窗口（display 0）时应仍为 `mumu12_nemu_ipc`。
  - 未验证项：本机无 MSVC 未本地编译（以 CI 为准）；`input -d … tap/swipe/motionevent` 在 display 2 的实际落点未实测（避免误触游戏）；ADB 路径比 nemu 慢，批量盘点耗时可能增加。
  - 遗留：`adb://` 驱动与 nemu 不可用时的 ADB 回退仍只抓 display 0；MementoMori 在 display 3 与 5 各有一实例，当前取编号最小者；nemu 的 `display_id` 编号语义仍未验证，故虚拟屏一律走 ADB。

- [ ] **RC37-02** **rc.37 全 5 阶段盘点跑完，但数据不完整（2026-12-18；数据完整性已于 2026-12-21 用 rc.39 实机验收通过，前置检查代码在 rc.41，待 CI 复验与实机验证）**
  - 原始目标：虚拟屏重定向后，全仓盘点必须既能跑通又数据完整，且速度回到 rc.26 水平；验收 = 重扫后从者≈341、礼装≈846、纹章≈247、保管室礼装 280。
  - rc.37 实测（日志 17:11–18:30，总耗时约 78 分钟）：从者 `items=48`（上次 341）、礼装 `429`（上次 846）、纹章 `259`（上次 247，多 12 条重复）、保管室礼装 `280`（一致）；账本 `warehouse_snapshots` 最新快照已被不完整数据覆盖（旧的 341/846/247 快照仍在，未删）。
  - 根因 1（已定位并修，rc.39）：虚拟屏上 `adb input swipe` 偶发被游戏吞掉（实机 `input -d 2 swipe` 连测，步长在 0–238px 间抖动，约 1/6 为 0；rc.26 的 nemu 触控步长稳定）。从者第 8 页吞掉滑动（`vp_diff=0.026`、thumb 不动），第 9 页只剩 `6x1` 已提交行，`ScrollDeduplicator` 把「已移动但零新增」也算成空滚动，连续 2 次 → 误判触底，16% 即停。修复：仅当视口未明显移动时才累计空滚动（`scroll.rs`，含回归测试）。
  - 根因 2（未解，礼装只扫到 429/841）：旧「步长翻倍/惯性」假设已被实机否定（步长从未超过 1 行≈241px）。快照对比：礼装前 11 行与旧快照完全一致，之后序列与旧快照整体不同且含重复，3/4/5★ 都缺。待重扫（rc.39）后若仍复现，需保留逐页预览图或加页间日志定位。
  - 实机附带观察：滑动结果不稳定，另有「列表莫名回到顶部」的现象一次（保管室，同一张卡 28/159 反复出现）。不在本次范围，先记录。
  - rc.39 实测（2026-12-21 10:26–11:16，日志 `ephemerisd-20261221.log`，账本快照已核）：从者 341 ✅、纹章 247 ✅、保管室礼装 280 ✅（根因 1 已验证：滑动被吞不再误判触底）；库内礼装仍只有 369（页头 841/1000）❌。
  - 根因 2（**已验证，2026-12-21 13:35**）：库内礼装页的「筛选」按钮为**橙色高亮=游戏内有筛选条件在生效**，礼装阶段 `filter=false` 不会检查/清除筛选，扫的只是筛选后的列表。
  - 证据 ①（预览图）：12-16 好的一次（846）是蓝色未激活；12-18（rc.37，429 条）与 12-21 上午（rc.39，369 条）最后一页都是橙色。
  - 证据 ②（步长）：坏的一次 69 页、thumb 步长 11.4px/页；好的一次 166 页、4.6–5.1px/页。每页滚动距离一致，只是被筛选的列表更短。
  - 证据 ③（对照重扫，rc.39，13:09–13:35，152 页 26.7 分钟）：本人清掉筛选后只重扫礼装，`items=846 matched=845 unknown=1`；新快照 `01a29719-…` 与 12-16 的 846 快照**逐项一致**（ID 多重集合、顺序、稀有度、锁定态全部相同），页头 841/1000 不变。
  - 结论：扫描器在虚拟屏下没有漏页；rc.37 的 429 与 rc.39 上午的 369 都是残留筛选造成的。具体是什么条件、谁设置的仍未确认（可能是我 12-16 到 12-18 实机排查时误触）。
  - 附带：保管室礼装扫完后「滚动回顶」只用约 12s，屏幕停在列表约 3/4 处（回顶没走完，不丢数据）。
  - 已实现并随 rc.41 提交（2026-12-21；rc.40 因前置检查多截一帧致既有测试失败，CI 未通过、未发布，由 rc.41 取代；**待 CI 复验与实机验证**）：
    - `ensure_in_game_filter_cleared` 前置检查：礼装/纹章等「不要求游戏内筛选」的阶段开扫前读「筛选」按钮颜色，橙色则「打开弹窗→回到初始设定(337,953)→决定→复核变蓝」，最多 2 次；清不掉则中止且不写账本；读不出颜色只告警不阻塞；手动模式（非自动导航）只告警。
    - 颜色阈值已对 38 张历史预览图复算，与已知情况完全一致（从者阶段橙、礼装/纹章/保管室蓝、两次坏礼装橙）。
    - 完整性校验：库内礼装/纹章扫描结果 < 页头容量 85% 时拒绝写账本（从者、保管室、限页、单页不适用）。
    - 日志：盘点开头加 `transport=`，每页加 `截图=…ms`，用于定位 PERF-01。
  - 未验证：「回到初始设定」坐标取自从者/保管室弹窗的 12-15 调试帧，礼装页签弹窗布局是否一致未实机确认；首次触发复位时需看日志 `[filter] 复位筛选`。
  - 剩余待办：① rc.41 CI 通过 + 实机验证前置检查（人为在礼装页签打开一个筛选后再扫，看 `[filter] 复位筛选` 日志与按钮是否变蓝）；② 回顶超时后复核 thumb 并补滚；③ 评估虚拟屏滑动改为更稳的实现（motionevent 序列实测步长约 196px，同样会被吞，未优于 swipe）。
  - 本条的「数据完整」验收已满足（从者 341、礼装 846、纹章 247、保管室 280）；「速度回到 rc.26 水平」未满足，见 `PERF-01`。
  - 注意：我在实机排查时误点开了一张从者详情/立绘全屏页，未改任何数据；需要你手动退出该画面。

- [ ] **TEST-FGO-LOCK-AUDIT** **桌面端「锁定态比对」全页签实测**：
  - 在 Flutter「资产图鉴 → 锁定态比对」页签下实测概念礼装与指令纹章回归（确认 `matches=true` 且全程只滑动不选卡、`已选中 0/999`）。
  - 实测新增「从者（自动剔除种火/芙芙）」页签比对，核对 `shop_skipped_materials` 与账本从者未锁数是否完全吻合。
- [ ] **TEST-FGO-AUTO-LOCK** **按需加锁外侧挂锁探针实测（`FEAT-FGO-16`）**：
  - 使用升级后的 `detect_card_padlock` 外侧挂锁探针跑一遍 Dry-Run（确认银框低星未锁卡不再被误判已锁、已锁卡 100% 跳过）与 1~2 张可控卡的实机单卡补锁 + 前后截图/审计留证校验。
- [ ] **TEST-FGO-V2** **V2 扩展插件与便携备份演练（`T5-01 / T5-02 / T5-04`）**：
  - 在「插件配置」页测试 6 套官方插件配置持久化保存与重新读取。
  - 一键演练 V2 Dry-Run 演练台：`fgo-present-box`（圣晶石保护 + 空位水位）、`fgo-fp-gacha`（友情池锁定 + 满仓清理循环）、`fgo-lottery-farmer`（无限池抽箱水位 + 3T 周回零圣晶石回体）。
  - 测试两套新增内置任务脚本（`fgo-cn-fp-gacha-cleanup-dryrun`、`fgo-cn-lottery-and-present-box-dryrun`）的 Dry-Run 预览。
  - 测试 `FEAT-V2-04`「一键导出脱敏配置包 → 预检 → 导入恢复」闭环（含错误 SHA-256 拒收）。

---

## 三、MementoMori & MuMu 12 工具集统一测试（`T5-03`）

- [ ] **TEST-TOOLKIT** **MuMu 12 / 多模拟器工具集与通用代理引擎实测（`rc.36`）**：
  - 验证多模拟器型号与网关识别、宿主机代理自动侦测、一键「ADB 反向隧道」代理套用（单台 / 全部在线设备）、连通性自检（`toolkit.test_proxy`）与彻底清除，以及针对 MementoMori 登录的代理/TUN 实机验证。
  - 验证环境检测、实时阶段进度条（`event.toolkit_progress`）、QooApp 直链下载安装、MuMu 官方谷歌安装器引导与旧 Go 谷歌安装器一键冲突清理（如已装）。
- [ ] **TEST-MM-HARVEST** **MementoMori（国际服繁中 / MuMu 12 `1920x1080`）实测**：
  - 用 `rc.42` 验证在第一屏「每月累計簽到彈窗」直接启动收菜能自动识别并安全领奖/点取消进入大厅（不再卡死），执行 `mm inspect` 检查标定后的覆盖层 PNG 与红点/画面状态识别，跑通 9 阶段 Dry-Run 试运行与小范围实机收菜（确认零花钻护栏与 4 大付费/抽卡禁止区零越界）。
  - 可选增强：若需实机启用「無窮之塔」与「競技場」子页收菜，补充提供这两页的 `1920x1080` 截图以完成最后 6 个次级锚点精确标定。

---

## 四、已知独立待查项与本机清理收尾（非阻塞）

- [ ] **OPEN-01** **灵基变还礼装页头标称 `841/1000` vs 实数/账本 `846`（差 5 张）**：已证实账本 846 与灵基变还整页实数 846 完全一致，差 5 张疑似游戏页头计数口径（如装备中/特定礼装），待有空核实。
- [ ] **OPEN-02** **`ce:9404470` 历史锁定态差异复核**：早期 `rc.21`/`rc.23` 快照受旧挂锁探针影响，待统一重扫后顺带确认。
- [ ] **AOCI-01** **AOCI 认知层骨架已入库，但 baseline 滞后且尚无 Entry（2026-12-18）**：
  - 现状：`AGENTS.md`、`aoci.txt`、`aoci.meta.txt`、`aoci.code.txt`（仅表头，0 个 Entry）、`.aoci/{config,baseline}.json`、`.gitattributes`（`* text=auto eol=lf`）作为 chore 提交，不涉及功能变更，故未 bump 版本、未打 tag。
  - 滞后：`baseline.json` 建于 2026-12-15（118 个文件），拉取上游后 33 个文件指纹漂移、30 个已跟踪文件（含 `toolkit.rs`、`fgo_v2.rs`、5 个 V2 插件等）未入 baseline。
  - 待办：需要完整索引时，按 AOCI Guide 走 `aoci_rules` → `aoci_maintain`/bootstrap 补写 Entry 并对齐 baseline；不要手改 baseline 或套模板生成语义。
  - 复验：`aoci_maintain` 返回 aligned，且 `aoci.code.txt` Entry 数覆盖 managed scope。
- [ ] **PERF-01** **rc.37 多显示屏重定向后实机速度明显变慢（2026-12-18，根因已定位，rc.38 已提交，待实测验收）**
  - 目标：虚拟屏下盘点速度回到接近 rc.26（约 2.2 s/页）的水平，同时保持截图/点击落在游戏所在屏。
  - 实测（rc.37 日志）：服务器 41 页，页间隔中位数 24.6 s（视觉处理仅 0.22 s）；rc.18–rc.26 为 2.1–2.2 s/页；约慢 11 倍。导航与识别已正确（`HubWithMenuButton → MenuDockOpen → FormationMenu → Inventory`），说明 RC36-01 的识别问题已修好。
  - 根因：虚拟屏一律走 `adb exec-out screencap -d <id> -p`，单次 3.3 s（设备端 PNG 软件压缩）；原始像素（不带 `-p`）1.2 s；对比 `nemu_capture_display` 约 15 ms。另外每次截图/点击都会先跑一次 `adb devices -l`（约 0.18 s）解析序列号。
  - 关键发现（已用 ctypes 加载 `external_renderer_ipc.dll` 逐像素验证）：**nemu 的 `display_id` 就是 Android 逻辑屏号**（nemu 2 ↔ FGO 屏差 0.9，nemu 5 ↔ MementoMori 屏差 0.0，nemu 0 ↔ 桌面差 4.2）；但个别屏 nemu 读不了（探测时 display 3 返回 rc=4），所以仍需 ADB 兜底。
  - 修复（rc.38）：虚拟屏优先 `nemu_ipc`（按逻辑屏号开会话），失败才走 ADB；ADB 回退改用原始像素并解析头；缓存 adb 序列号；nemu 可用时不再为标定多截一帧。
  - 备注：同一 FGO 的 `ActivityRecord` 可能在两个 display 下各出现一条（本机 display 2 与 6 同为 `82671976`），按编号最小取，与 `mTopFocusedDisplayId=2` 一致。
  - rc.39 实测（2026-12-21，用户确认 FGO 在独立窗口）：上午全量页间隔中位数 12.0–13.4 s，下午礼装重扫 11.6 s（视觉仅约 0.2 s）；礼装 151 页耗时 26.7 分钟，rc.26 时约 6 分钟。**未达标**。
  - 待定位：日志没有 `transport` 字样，无法确认 nemu 是否生效；rc.41 已在日志加 `transport=` 和每页 `截图=…ms`，下一次实机扫描即可区分「截图慢」还是「翻页等待慢」。
  - 验收：同一盘点任务页间隔中位数 < 5 s（截图约 15 ms，点击仍走 ADB 约 0.2–0.5 s，不会精确等于 rc.26 的 2.2 s）；transport 显示 `mumu12_nemu_ipc_display2 (FGO on com.bilibili.fatego)`（nemu 不支持该屏时为 `mumu12_adb_screencap_display2 (…)`，约 1.2 s/帧）；nemu 失败时自动降级到 ADB 且仍能完成盘点。
- [x] **REPO-01** **`Cargo.toml` 的 `repository` 与真实远程不一致（2026-12-18，已于 `rc.42` 修正）**：
  - 已将 `[workspace.package] repository` 改为 `https://github.com/InoriHimea/ephemeris`。
- [ ] **SEC-01** **启用 GitHub 私密漏洞报告（需仓库所有者在网页操作，2026-12-18）**：
  - 现状：`private-vulnerability-reporting` 查询结果为 `enabled: false`；`SECURITY.md` 已写好降级路径（开不含细节的 Issue 请求私下联系），但首选链接 `…/security/advisories/new` 当前不可用。
  - 待办：仓库 Settings → Code security → Private vulnerability reporting → Enable。
  - 复验：`gh api repos/InoriHimea/ephemeris/private-vulnerability-reporting --jq .enabled` 返回 `true`。
- [ ] **CLEAN-01** **本机调试临时文件清理（删除前需本人确认）**：`~/.ephemeris/_shop_dbg*`、桌面 `ephemeris-ci-rc28-test`、已停临时测试端点 `ephemeris-rc28..32-test`。

---

## 五、V3 多形态插件生态与插件仓库研发规划（`T6`，2026-12-21 提出，待排期）

> 本节规划基于 [feature.md](feature.md#v3-多形态插件生态与插件仓库2026-12-21-规划待排期) 的四级信任分层（`Tier 0 ~ Tier 3`），在 V1/V2 统一实机验收收口后按序推进；所有新运行时必须 100% 遵守零解锁红线（`FEAT-SAFE-01`）与 `Fail-Closed` 安全宪法。

- [ ] **T6-01** `[Docs/ADR]` **架构决策与统一插件契约规格定稿（`ADR-015` / `FEAT-V3-01`）**：
  - 编写 `ADR-015`：明确官方内置插件继续 Rust 静态链接 + 热更数据包、不对社区开放 `.dll`/`.so` 动态库、确立 Tier 0–3 多形态插件分层与 IPC 4 层纵深隔离方案。
  - 更新 `docs/specs/ipc-and-plugin-abi.md`，定义统一的 `manifest.toml`（`runtime.kind`、权限集合、目标游戏/账号隔离字段）与插件信任策略。
- [ ] **T6-02** `[Core]` **Tier 0 纯声明式插件执行器与热加载（`FEAT-V3-02`）**：
  - 扩展 `core-plugin-host` 与 `ephemerisd`，将纯数据 `.epkg`（锚点/禁区 + 状态分类 + DAG `pipelines/*.json` + `config.schema.json`）注册为可调度插件，打通 Dry-Run 预览、任务脚本与 Cron 调度。
  - 复验：用纯声明式 `.epkg` 在 `MockReplay` 上完整跑通至少 1 条收菜/弹窗清理链路，且零代码执行、禁区拦截生效。
- [ ] **T6-03** `[Core/SDK]` **Tier 1 Wasm Component Model (WIT) ABI 与宿主真执行桥接（`FEAT-V3-03`）**：
  - 定义 `wit/ephemeris-plugin.wit`（覆盖只读视觉、只读账本、计划输出与受控 HAL 原语，永久不暴露解锁与裸点击）。
  - 将 `core-plugin-host::sandbox` 从裸 `i32` 占位导入升级为 Wasmtime Component Model，在 `ephemerisd` 中打通 `installed_plugins` 的真实调度、内存/Fuel 限额与 Ed25519 验签执行。
- [ ] **T6-04** `[SDK/CLI]` **多语言 Wasm 插件模板与 `.epkg` 工具链（`FEAT-V3-03`）**：
  - 提供 Rust + 至少 1 种非 Rust 语言（如 TinyGo 或 AssemblyScript/C）的 WIT 示例插件，验证同一套 `.wit` 可跨语言编出 `.epkg`。
  - 在 `ephemeris-cli` 中新增 `plugin pack / sign / verify / inspect` 命令并接入 CI 回归测试。
- [ ] **T6-05** `[Core/IPC]` **IPC 独立进程插件协议与生命周期看门狗（`FEAT-V3-04`）**：
  - 实现私有通道拉起（匿名 stdio 或随机名 Named Pipe/UDS）+ 一次性 Session Token 鉴权 + Capability Scope 权限拦截 + 只读共享内存帧（`FILE_MAP_READ` / `PROT_READ`）。
  - 实现心跳检测、单次 RPC 超时强杀、连续崩溃熔断（Circuit Breaker），并打通全局 `F12` 急停即时断链与 `Quota Token` 吊销。
- [ ] **T6-06** `[Windows/Linux]` **IPC 插件 OS 级纵深沙箱落地（`FEAT-V3-04`）**：
  - 跨平台子进程启动器：强制 `env_clear()`（屏蔽宿主 `PATH`、`HTTP_PROXY`、API Key 等敏感环境变量）与独立工作/缓存目录隔离。
  - Windows：强制绑定 **Job Object**（`KILL_ON_JOB_CLOSE`、内存/CPU/进程数上限、`UILIMIT` 禁剪贴板与跨窗消息），为 Tier 2 落地 **AppContainer / Low Integrity**（默认无网无盘，物理阻断私连 `127.0.0.1` ADB 端口）。
  - Linux：落地 `PR_SET_PDEATHSIG` + cgroups v2 资源限制 + Landlock / 无网命名空间（`bwrap --unshare-net`）。
- [ ] **T6-07** `[Core/Optional]` **嵌入式轻量脚本（Luau/Rhai）与远程 HTTP/MCP 决策通道 PoC（`FEAT-V3-05`）**：
  - 评估并实现嵌入式无 IO/带指令上限的轻量脚本引擎（Luau 或 Rhai）原型，支持低门槛活动/筛选脚本。
  - 将 `ai_assistant` 抽象为通用远程决策插件接口（脱敏摘要/裁剪图出站，规划 JSON 入站经本地静态校验与护栏把关）。
- [ ] **T6-08** `[Registry/UI]` **社区插件仓库规范与 Flutter 插件市场页（`FEAT-V3-06`）**：
  - 制定可静态托管（GitHub Pages / CDN）的 `registry.json` 索引结构、哈希与 Ed25519 签名链规范，支持官方源与第三方源。
  - 在 Flutter 桌面端新增插件市场/管理页：展示 Tier 0–3 权限分级徽章、高权限插件二次确认弹窗、一键安装/升级/启停/卸载及运行态资源监控。
- [ ] **T6-09** `[Security/Test]` **插件生态对抗安全测试与开发者指南更新**：
  - 补齐自动化对抗回归测试：Wasm 死循环 Fuel 熔断、跨插件账本越权拒收、Tier 2 IPC 断网私连本地端口被拒、子进程 OOM/超时连带清理、篡改 `.epkg` 签名拒收、高危动作无 `Quota Token` 拦截。
  - 同步更新 `docs/plugin-dev-guide.md`，补全声明式、WIT 多语言与 IPC 插件开发与上架指引。

---

## 六、发版与环境备忘

- **正式发版门禁**：统一实机测试验收通过后，由本人明确确认再打 `v1.0.0` 正式 Git Annotated Tag 发布 GitHub Release（当前日常开发推送 `main` 仅产出正式 SemVer 测试构建并自动归档至 Google Drive，不自动推 `v*` Tag）。
- **本机构建备忘**：Windows 本机不安装 MSVC Build Tools，所有 Windows x64 二进制与 Flutter 客户端构建统一由 GitHub Actions Windows Runner 执行。
