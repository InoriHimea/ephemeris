# Ephemeris（星历）研发任务规划（TODO & Unified Test Checklist）

- **对应基线**：`spec-v1.1.0` · **当前工程版本**：`v1.0.0-rc.44`（`2026-12-21`）· **活跃规格与红线**：[feature.md](feature.md) · **功能月度归档**：[feature-m.md](feature-m.md) · **任务月度归档**：[TODO-m.md](TODO-m.md)（最新分区：[2026-12](docs/archive/todo/2026-12.md)）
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

- [ ] **RC41-01** **rc.41 礼装盘点中途出现 3 页异常画面，被当作数据写入账本（2026-12-21，守卫已随 rc.43 发布，CI 全绿，待实机验证）**
  - 原始目标：全仓盘点结果必须与游戏一致，异常画面不能进账本。
  - 现象：2026-12-21 16:45–17:08 的礼装盘点（rc.41，`transport=mumu12_nemu_ipc_display2`）`items=887 matched=851 unknown=36`，期望 846；与 13:35 的 846 快照对比：多 12 条、少 6 条（5 张 `ce:9408020`、1 张 `ce:9407940`）、另有 35 条 `__unknown__`。
  - 日志（16:58:15–16:58:27）：第 82 页 `5x1 命中=0 未知=3 thumb=None 截图=3505ms`；第 83、84 页 `8x2 命中=0 未知=16`（84 页 thumb=248 即列表顶部）；第 85 页起 thumb 回到 709，与第 81 页同位置，之后 86/87 页 `vp_diff≈0` 静止数页再继续。第 82–84 页没有任何已识别卡片，却被合并进账本。
  - 根因（部分确认）：现有保护只拦 `LoadingTransition` 与 `FilterDialog`，对「整页零命中、全未知」或网格列数异常（8 列）的画面没有保护，滚动条读不到（`thumb=None`）也不拦。发生了什么画面（滑动被当成点击而打开了卡片详情？弹窗？用户碰了模拟器？）日志无法判断，需要本人回忆 16:58 前后是否操作过模拟器。
  - 影响：这份坏快照已是最新的库内礼装快照（`01a297db-…`）；13:35 的 846 好快照仍在账本。
  - 用户确认（2026-12-21）：16:58 前后在模拟器里下载 MementoMori，应为误触/界面切换导致；不论成因，异常画面都必须有兜底。
  - 已实现并随 rc.43 发布（2026-12-21，CI：Linux 139 项测试全过，Windows 构建通过，已发预发布 Release；本机无 MSVC 未编译）：`page_anomaly_reason` 页面异常守卫，位于盘点循环里空列表判定之后、第 1 页标定之前；单页识别（`single_page`）不启用。
    - 判异常：整页无命中且未知 ≥ 3；网格列数不是 5/6；滚动条消失；滚动条相对上一个已接受页突变 > 120px（正常单页步长 5–18px）。
    - 动作：不合并、不滑动，每 1.5 s 重截一次，最多 12 次（约 18 s，覆盖本次 15 s 的干扰）；仍异常则中止本阶段、不写账本。
    - 有意放宽：前两条依赖识别结果，只在加载了特征包且不是「从者 + skip_materials」时启用（后者的底部 EXP/Fou 尾部本来就是全未知，另有提前停扫逻辑）；滚动条两条规则始终启用。
    - 历史回放：把规则套到 12-15 起所有历史盘点日志，唯一的正常扫描误报来源是上述「从者 skip_materials 尾部」，已排除；其余命中的都是真异常（12-15 误扫非仓库界面写入的 26/45/45 件垃圾快照，以及本次 16:58 三页）。
  - 待办：① rc.43 实机验证（难复现：可在扫描中途手动点开一张卡的详情页，看日志 `画面异常` 与是否中止且不写账本）；② 复扫礼装验收 846 且 `unknown≤1`；③ ~~坏快照 `01a297db-…`（887 件，含 36 条未知）~~ 已于 2026-12-21 17:55 经本人同意删除：先用 SQLite 在线备份到 `~/.ephemeris/backup-before-delete-20261221-175507.db`（integrity ok），再在一个事务里删 887 条 `assets` 与 1 条 `warehouse_snapshots`；库内礼装最新快照回到 13:35 的 846 好快照（`01a29719-…`，846 条完整），`integrity_check`/`foreign_key_check` 均通过；`audit_logs` 里提及该快照 ID 的 1 条审计记录按追加式审计保留。
  - 附带观察：`ScrollDeduplicator` 在异常页之后回到同位置时已正确去重，但 82–84 页的 3 页垃圾行已落账。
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
- [ ] **MM-01** **MementoMori 收菜「没有任何点击命中」（2026-12-21，rc.41；点击后复核已随 rc.43 发布，CI 全绿，待实机验证）**
  - 原始目标：MuMu 12 上对 MementoMori 跑 9 阶段收菜，Dry-Run 能认出界面，实机模式的点击要落在正确的按钮上。
  - 现象：17:26、17:31 两次 Dry-Run `stages=9/9 taps=0/70`；17:35 实机 `stages=9/9 taps=68/70 diamond_blocks=0`。程序认为点了 68 次，本人观察屏幕上一次都没命中，结束时仍停在首页。
  - 已实测排除：`adb input -d <显示屏号> tap` 在 MementoMori 的虚拟屏上**本身是有效的**。受控测试（本人同意）：对当前显示屏点「公會」(物理 1462,854)，画面切到「公會資訊」页，两次点击（公會、主頁）都生效，游戏已恢复首页，未领取/消耗任何东西。坐标换算、点击方式、屏幕选择逻辑都没问题。
  - 根因：**有两个独立的可能原因，17:35 那次具体是哪个没有留下证据**。
    - 原因 A（另一会话于 rc.42 修复，`feature` 提交 `0c6424a`）：每日首次进游戏弹出全屏「每月累計簽到彈窗」，盖住底栏且没有右上角 `X`，收菜的固定点击全部点在弹窗上。rc.42 已加 `clear_blocking_modals_before_hub` 在开跑前自动清弹窗。本机 17:33 的 `mm_harvest_before` 截图是干净首页，**没有**弹窗，所以这次是否因此失败没有直接证据。
    - 原因 B（本会话实测发现，rc.43 加护栏）：**MementoMori 的虚拟屏编号会变，程序在任务开头解析一次后就一直用旧编号**。
    - 实测：测试期间 MementoMori 的 task 从 t45 变成 t46，所在虚拟屏从 **display 12 变成 display 13**（旧 display 12 消失，另出现 display 14）；用旧编号 12 点击与截图都失败（`screencap` 报 `Status: -2`，`input -d 12 tap` 返回 0 但无任何效果）。
    - 17:35 的实机收菜**也可能**遇到同样情形：MementoMori 在任务期间被重启/重开（本人当时正在下载并反复开关 MementoMori），屏幕编号变化后，程序继续向已消失的屏发点击，`adb input` 对不存在的屏也返回成功，所以 68 次都被记为「已执行」。
    - 代码侧缺口：`run_mm_daily_harvest_with_driver` 每步点击前不复核画面，也不校验绑定的屏是否还存在；整个 9 阶段共用开跑前截的一张图。
  - 仍未确认：17:35 当时是否真的发生了屏幕切换或弹窗遮挡（日志只有 `taps=68/70`，没有编号变化记录；`mm_harvest_after` 那张只有立绘的图与「点到了黑屏/旧屏」不矛盾，但不是决定性证据）。
  - 已实现并随 rc.43 发布（CI 全绿，含 4 个新增测试与上游 3 个弹窗清理测试）：`run_mm_daily_harvest_checked(…, verify_tap_effect)`，实机入口 `run_live_mm_daily_harvest` 默认开启；原 `run_mm_daily_harvest_with_driver` 保留为不复核的版本（仅回放测试用）。
    - 开跑前画面是黑屏 → 拒绝点击；每次点击后重截：黑屏、无法截图、连续 5 次变化比例 < 1.5% → 中止并报错（Dry-Run 不受影响）。
    - 新增 4 个测试：黑屏/变化比例辅助函数、无效点击中止（恰好 5 次点击后中止）、黑屏拒绝开跑（零点击）、每次点击都变画面时完成。
    - 未做：没有在屏编号变化后自动重新解析绑定，只做到检测并中止（原待办①的校验部分）；FGO 盘点循环的同类校验由 RC41-01 的页面异常守卫覆盖（黑屏时网格列数为 0 会被判异常）。
  - 待办：
    - ① 点击前校验：任务开始与每个阶段开始时，确认绑定的显示屏仍有 MementoMori 的 `topResumedActivity`，且截图不是黑屏；屏号变了就重新解析并绑定，解析不到则中止。
    - ② 每步点击后重新截图，核对界面确实切换；没切换则重试，仍不行则中止该阶段并报告，而不是把后面的点击连点完、仍记为 COMPLETED。
    - ③ 开跑前确认画面是 MementoMori 首页，不是则拒绝点击。
    - ④ 同样的屏号漂移对 FGO 也成立（FGO 也在虚拟屏上），盘点循环里也应复核。
    - ⑤ 修好后重跑 Dry-Run + 实机收菜验收；验收期间请不要开关 MementoMori。
- [ ] **PROC-01** **并行会话合并流程（2026-12-21）**：本仓库有另一个会话/来源（提交作者 `Ephemeris Architect`）也在向 `main` 推送，且同样在改 `mm_runner.rs`。
  - 经过：我推 rc.42 时被拒（远端已有同名 rc.42 的 `0c6424a`），但命令里的管道吞掉了失败码，后面的 tag 仍被推出；已取消该 tag 触发的构建（未发布 Release），并在本人同意后删除远端 `v1.0.0-rc.42`，改发 rc.43（`1134b34`）叠在上游 rc.42 之上。
  - 教训：① 推送分支与 tag 必须分步检查退出码，不能经 `| tail` 之类的管道；② 动手前先 `git fetch` 看远端是否已有新提交；③ 版本号冲突时让后到者让号。
  - 待办：与本人确认并行会话的分工，避免再同时改 `mm_runner.rs`。
- [ ] **TOOLKIT-01** **「ADB 反向隧道」代理套用后游戏无法登录、无法下载更新（2026-12-21 22:0x，rc.43，调查中：套用与链路实测正常，等本人提供游戏报错）**
  - 原始目标：MuMu 12 内的 MementoMori 能通过宿主机代理（127.0.0.1:7890）登录并下载更新。
  - 现象（本人报告）：在 rc.43 里点「应用 ADB 反向隧道」，界面提示失败，游戏登录不了也下不了更新。
  - 日志事实：`ephemerisd-20261221.log` 22:01:30、22:01:54、22:02:18、22:03:09 共 4 次 `[toolkit] 已透過「ADB 反向隧道」將宿主機 127.0.0.1:7890 套用至 MuMu 模擬器 12[emulator-5554]` 均记为成功，没有 WARN/ERROR；即「套用」这一步日志视为成功，实际不通。
  - 待查：① 界面的「失败」来自哪一步（套用 / 连通性自检 `toolkit.test_proxy`）；② 反向隧道与模拟器内 `http_proxy` 设置的真实状态（`adb reverse --list`、`settings get global http_proxy`）；③ 宿主机 7890 代理本身是否在监听；④ 游戏（Unity）是否读系统 HTTP 代理（提示里已写 Unity 部分连线不读，需 TUN）。
  - 实测结果（2026-12-21 22:10–22:25，全部只读，未点游戏、未改任何设置）：**套用本身没有坏，复现不出「套用失败」**。
    - 模拟器内状态：`adb reverse --list` = `tcp:7890 tcp:7890`；`global http_proxy=127.0.0.1:7890`、`global_http_proxy_host/port` 均已写入。
    - 端到端：在模拟器内经隧道向 127.0.0.1:7890 发 `GET http://connectivitycheck.gstatic.com/generate_204` 得 `204`，发 `CONNECT www.gstatic.com:443` 得 `200 Connection established`。
    - 宿主机：mihomo（pid 21700）监听 `0.0.0.0:7890`，IPv4/IPv6 回环均可连；**TUN 实际开着**（有 `Meta` 网卡，路由 `128.0.0.0/1 → Meta`；`work/config.yaml` 里 `tun.enable: false` 是底稿，被 mihomo-party 运行时覆盖）。因此模拟器的直连流量本来就被透明代理，系统代理是冗余的。
    - 自检：`test_device_proxy` 里的 `nc -z -w 3` 探测命令在模拟器里实际返回 `EPH_PROXY_OK`；`parse_adb_reverse_list` 能解析 `host-16 tcp:7890 tcp:7890`。
    - 游戏：22:03 重启（task 46→47，屏 13→14），停在标题画面「TAP TO START」，显示 `Server: Asia(UTC+8)`、`Ver.5.4.2`、世界 2；logcat 无网络报错。真正的登录/更新检查在点「开始」之后，尚未观察。
    - 教训：我最初测隧道时用 `nc` 读文件，因半关闭得到 0 字节，一度误判隧道不通；保持 stdin 打开后恢复正常。
  - 待本人提供：① 界面提示「失败」的原文/截图；② 在游戏里点「TAP TO START」后出现的提示原文。有了这两条才能区分：Unity 不读系统代理 / 系统代理+TUN 叠加冲突 / 游戏自身更新源问题。
  - 候选做法（需本人同意再改设置）：既然 TUN 已开，清除系统代理后重试一次，做 A/B 对照。
  - 验收：套用后在模拟器内用浏览器/QooApp 能经代理访问外网；MementoMori 能登录并更新。
- [ ] **MM-02** **MementoMori 收菜绝大多数步骤没有成功，流程需整体优化（2026-12-21，rc.43；等待与失败隔离已随 rc.44 发布，CI 全绿，待实机验证与锚点校准）**
  - 原始目标：9 阶段收菜在真机上每一步都点准、点到位，慢加载的页面不能被当作「已到达」。
  - 本人反馈：网络已正常；收菜基本没有成功，只有「关闭窗口的 X」点得比较准；原因是有些页面加载慢，固定等待不够；整个流程需要继续优化。
  - 日志证据（22:22–22:26，rc.43 实机，已点 34 次）：约一半点击「画面无明显变化」，后 5 次连续无变化触发中止；本人随后 22:27 急停。无变化的包括「領取自動戰鬥收益」「打開高速戰鬥彈窗」「進入公會討伐」「進入祈願之泉」「一鍵領取已完成遠征」「進入無窮之塔」「無窮之塔掃蕩」等，即打开子页面与页内按钮；而「關閉…彈窗」类大多是本就无弹窗的 no-op。
  - 实测支撑：我 22:1x 点「公會」后 2.5 秒仍是整页空白 + `Loading`（平坦像素 0.87 vs 正常页 0.11–0.17），固定等待约 0.8–1.2 秒必然截到这种画面。
  - 已实现并随 rc.44 发布（2026-12-21；CI：Linux 146 项、Windows 144 项测试全过，0 警告；预发布 Release 已出）：
    - 每次点击后 `wait_for_settled_frame` 轮询到「非加载页且稳定」，最长 10 秒；
    - `tolerate_no_change`：关弹窗/确认所在页允许无变化；其余无变化先重试一次，带钻石护栏的不重试；
    - 失败只废一个阶段（`FAILED_NO_EFFECT`），存 `mm_fail_*` 前后截图证据（每轮 ≤ 6 组），回主页后继续；连续 2 阶段失败/持续黑屏才整轮中止；
    - 新增 10 个测试，含 `MockReplayDriver::with_advance_on_tap`。
  - **仍未解决（本条的核心剩余项）**：子页面按钮锚点是估算值，`calibrated=false`；等待只解决「没加载完就点」，解决不了「点的位置本身不对」。需要逐页真机截图来校准：冒险页/自动战斗宝箱弹窗/高速战斗弹窗/礼物箱/好友/公会/公会讨伐/试炼总览/祈愿之泉/无穷之塔。
  - 待办：① rc.44 实机跑一轮，收集 `mm_fail_*` 证据与日志里的「等待 N ms」；② 据此逐页校准锚点（可由本人逐页导航我只读截图，或本人同意我只做导航类点击）；③ 校准完成后把 `calibrated` 置 true；④ 评估把 `step_delay_ms` 默认值降低（现在等待由轮询兜底）。
  - 验收：一轮 9 阶段实机收菜，各阶段 `COMPLETED` 且有实际领取效果，无 `FAILED_NO_EFFECT`。
- [ ] **MM-CALIB-01** **MementoMori 子页面锚点逐页实机校准（2026-12-21，第一轮实测完成，未改代码）**
  - 原始目标：9 阶段收菜用到的每个按钮坐标都与实机画面一致，为后续 rc.44 测试做准备。
  - 用户要求：先核实实际位置，再做测试。
  - 授权边界：仅导航类点击（打开页面/切页/关闭/返回），未点任何领取/派遣/扫荡/挑战/签到按钮，未花资源。测试后游戏已回到主页大厅。
  - 截图证据：`~/AppData/Local/Temp/mmprobe/cal/*.png`（00_start 至 16_lobby_end，1920x1080 逻辑坐标）。
  - **结论：9 阶段用到的 22 个锚点里只有约 7 个准确；3 个会点到危险动作，必须禁用。**
  - 实测准确（可直接用）：
    - 底部导航：`nav_lobby` (172,1030) 实测=标定一致；`nav_characters`、`nav_inventory` 一致。
    - 大厅：礼物箱 (1482,862)、好友 (1743,862)、任务 (1863,862)、公告 (1623,862) —— 标定的 `lobby_gift_box`(1588,872) 右偏 106、`lobby_friends` 右偏 95、`lobby_missions`(1648,48) 完全错，均需改。
    - 礼物箱「全部領取」(1638,866) 与 `gift_claim_all` 一致；好友「全部領取/贈送」(1686,896) 与 `friends_send_receive_all` 一致；祈願之泉「全部領取」(1646,891) 与 `fountain_claim_all` 一致；任务第 1 行「領取」(1623,378) 与 `missions_claim_all` 一致（只是第 1 行，不是全部）。
    - 试炼总览：`trials_fountain` (702,499) 一致；`trials_tower` (1506,674) 偏 20px；古競技場卡片中心 (1002,617)。
    - 公会：`guild_raid_entry` (1160,675) 一致（讨伐战卡片约 1100–1640, y 400–940）；讨伐页「掃蕩」约 (1399,889) 与标定基本一致。
    - 冒险页：`adventure_fast_battle_open` 实测 (1825,885)，标定 (1891,892) 偏右 66px。
    - 无穷之塔内部：`tower_sweep`、`tower_price_roi` 标定都在 (1638,895)，**那是「挑戰」按钮**；塔内页没有「掃蕩」按钮（只有挑戰與剩餘次數）。
  - **必须处理的安全问题**：
    - `nav_guild` 标定中心 (1450,1020) 落在「聊天」页签；公會页签实测 (1748,1030) 在抽卡禁区 (1585–1770, 970–1070) 内，**导航到公会会被禁区拦截**（需把禁区边界或导航坐标处理清楚）。
    - `tower_sweep` / `tower_price_roi` 指向「挑戰」→ 会开始战斗；`adventure_claim_idle` (960,825) 紧贴「挑戰首領」按钮上沿；`arena_*` 三个锚点（challenge_open/opponent_bottom/price_roi）全部落在对手列表的空白处，`arena_challenge_open` 实际应点每行右侧的「挑戰」(x≈1638)。
    - `adventure_idle_chest` (960,725) 是金币装饰，不是按钮；「領取自动战斗收益」在这个冒险页上不存在（只有「挑戰首領」和右下「組隊」「高速戰鬥」）。
    - 礼物箱的 `modal_close` (1800,87) 落到「？」帮助图标上（不是 X）；弹窗底部的「關閉」在 (960,960)。高速戰鬥弹窗没有 X，只有左上「取消」(805,822) 与「高速戰鬥」(1116,822)；它的钻石价格图标在 (600,616)，而 `adventure_fast_battle_price_roi` 标定区压在执行按钮上 → **零花钻护栏等于失效**。
    - 公会资讯页没有「簽到」按钮（`guild_checkin` 无对应）；任务页只有逐行領取，没有「全部領取」。
  - 加载慢：古競技場点击后 11 秒仍在 Loading；公会/礼装等约 3–5 秒；这正是 rc.44 等待轮询要解决的。
  - 待办：① 把上面实测坐标写回 `game-mementomori` 默认锚点（含价格 ROI、导航、弹窗按钮）；② 删除不存在的动作（idle chest/claim、guild_checkin、tower_sweep、fountain_dispatch）或在计划里改为「不存在」并给出提示；③ 修正禁区与 `nav_guild` 的冲突；④ 对剩余未打开页面（巅峰竞技场、幻影神殿、时空洞窟、公会讨伐确认弹窗、奖励结算弹窗）补测；⑤ 实机重跑 9 阶段验证。
- [ ] **TEST-MM-HARVEST** **MementoMori（国际服繁中 / MuMu 12 `1920x1080`）实测**：
  - 用 `rc.42`/`rc.43` 验证在第一屏「每月累計簽到彈窗」直接启动收菜能自动识别并安全领奖/点取消进入大厅（不再卡死），执行 `mm inspect` 检查标定后的覆盖层 PNG 与红点/画面状态识别，跑通 9 阶段 Dry-Run 试运行与小范围实机收菜（确认零花钻护栏与 4 大付费/抽卡禁止区零越界）。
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
  - rc.41 实测（2026-12-21 16:45–17:08，礼装 149 页）：`transport=mumu12_nemu_ipc_display2 (FGO on com.bilibili.fatego)`，nemu 已生效；页间隔中位数 8.9 s（rc.39 为 11.6 s，仍未达 < 5 s）。
  - 拆分：视觉识别中位数 0.16 s；`截图` 中位数 836 ms（范围 0.67–3.5 s），**不是**早先 ctypes 实测的约 15 ms；其余约 7 s 在翻页后的「等稳」循环（最多 7 轮，每轮 140 ms + 一次截图 + 校准/归一化）加上一次 `adb input swipe`（约 0.5 s 滑动 + adb/Java 启动）。
  - 待办：① 查 `nemu_capture_display` 为何单次约 0.8 s（会话是否按帧重建、是否在等虚拟屏出帧）；② 把「等稳」循环从最多 7 轮降到 2–3 轮，或改用滚动条 thumb 位置判稳；③ 以上两项做完再复测页间隔。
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
