# Changelog & 版本迭代记录

本项目所有架构方案演进与后续代码里程碑发版记录均维护于此文件，并通过 Git Annotated Tag 进行版本标记。

---

## [v1.0.0-rc.65] - 2026-12-26

Not yet verified on a live device.

### Added

- **MementoMori one-click screenshot**: a new button on the MM page saves one raw frame via `device.capture` (normalized to 1920x1080, `game_hint=mm`) into `~/.ephemeris/screenshots/mm_shot_<ts>.png` and shows the saved path, for collecting evidence of popups the automation does not yet recognize (e.g. the addendum-update download dialog).

### Fixed

- **Multi-day event sign-in**: the popup is now handled with the 「領取 → 可領取 → X」 priority — after the selected day is claimed, a day still marked 「可領取」 is selected and claimed too (up to 3 claims and 3 card selects), then the popup is closed. The `EventSignInClaim` stage reuses the same block instead of fixed double claims, and recovery never selects cards.
- **Moved lobby icons**: `lobby_event_signin` and `lobby_world_reward` are located by their on-screen label text instead of fixed slots; a missing icon on the lobby completes the stage as empty with a saved screenshot instead of tapping a stale coordinate.
- **Adventure page gate**: `adventure_idle_bag` / `adventure_fast_battle_open` no longer tap while the lobby is still on screen (the fast-battle slot used to overlap 任務); a confirmed wrong page fails the stage with a `mm_gate_*` screenshot.
- **Reward overlay**: the 「獲得道具」 overlay is classified as a `RewardOrNoticePopup`; preflight, recovery, and every stage step dismiss it by tapping the blank area before continuing.
- **Gate-failure evidence**: VIP / guild / adventure / lobby-entrance gate failures now log a WARN and save `mm_gate_{ts}_s{idx}_{key}.png` so the blocked frame is always recoverable.

---

## [v1.0.0-rc.64] - 2026-12-25

### Added

- **三栏可视化脚本与截图自动裁剪工作台（`ephemeris.script.v2`）**：
  - **按游戏绑定截图与自动元素裁剪**（`script.capture_and_extract` / `script.crop_element`）：自动定位对应游戏的 MuMu 12 虚拟显示屏（MementoMori / FGO 国服 / PCR 台服）截取并归一化保存 `1920×1080` PNG，自动提取裁剪 4 类候选元素（`button` 操作按钮、`title_header` 标题文字、`badge_indicator` 红点角标、`price_guard` 钻石价格护栏）并标注禁区重叠，同时支持在画布上鼠标拖拽手绘框选。
  - **一键插入控制流与单文件分享包**：支持将裁剪元素一键插入 `If/Else` 条件分支（`if_condition`）、受控点击动作（`ui_action`）或有界优先级循环块（`priority_loop`，`max_rounds ≤ 25`）；日常编辑存本地 PNG，导出 `.ephscript.json` 分享包时自动内嵌引用元素的 Base64 PNG，导入时自动校验并解包入库。
- **可选 AI 辅助异常判断与编辑器 AI 动态节点**：
  - **异常自动请求 AI 判断**：当用户已在「AI 辅助」页启用多模态模型与异常恢复时，`ui_action`（元素未匹配且开启 `ai_fallback_on_fail`）与 `priority_loop`（整轮无规则命中且开启 `ai_fallback_when_stuck`）会自动请求 AI 诊断弹窗遮挡单步关闭、等待加载或已完成安全跳过（受 `max_recovery_attempts ≤ 5` 硬上限约束）。
  - **编辑器放入 AI 动态判断节点**：支持在可视化编排器中直接插入 `ai_decision` 动态步骤（`branch` YES/NO 条件分支模式或 `assist_action` 单步辅助动作模式，可绑定裁剪元素作为高清局部聚焦图，并支持 `abort` / `no_branch` / `skip` 未启用降级策略）以及 `ai_judge` 视觉条件。
  - **宿主机确定性安全护栏**：所有视觉动作与 AI 建议点击坐标均强制通过当前游戏禁区（含 VIP 特权页场景购买禁区）、抽卡/购买/解锁黑名单、零付费货币像素护栏校验，并接入 `F12` 全局急停。

---

## [v1.0.0-rc.63] - 2026-12-25

Not yet verified on a live device.

### Added

- **MementoMori VIP daily gift**: a new `VipDailyGiftClaim` stage claims the free VIP chest (精選組合 → 鑽石商店 → VIP 特權 → VIP2 每日福利). The chest is tapped only when its claimable badge is present, each step verifies the page before tapping, and every purchase control stays a forbidden zone. When the gift is already claimed the stage returns to the lobby without touching the chest.
- **Unsweepable raid bosses are reported**: when a guild raid boss could not be swept at all, the MementoMori page shows a notice with a thumbnail of that raid page (click to enlarge), and `ephemeris-cli` prints the same message and screenshot path. The notice cannot tell a spent boss from one that was never challenged. 挑戰 is never tapped.

### Fixed

- **Guild raid sweep never ran**: 掃蕩 opens a confirmation dialog the plan did not press, so the following popup-dismiss tap cancelled it. The stage now confirms each sweep, sweeps each boss up to twice, moves to the second boss only when the arrow carries a red dot, treats a greyed 掃蕩 as absent, and waits for the guild pages to finish loading before tapping. The sweep tap is exempt from the lobby shop forbidden zone only on a verified raid page.

---

## [v1.0.0-rc.62] - 2026-12-24

### Added

- **工具箱免宿主機 TUN 代理支援非本機 / 局域網代理位址**：方案一（MuMu Root 透明代理）與方案二（SocksDroid）現在均支援填入非本機代理（例如 `192.168.51.160:37905`）：自動驗證 TCP 連通性並跳過 `adb reverse` 改走模擬器直連，且在 `EPHEMERIS_TPROXY` 鏈頂部自動補入 `-d <代理IP>/32 -j RETURN` 防環路規則。

### Fixed

- **首次 `adb root` 後建立 ADB 反向隧道失敗**：`adb root` 重啟 `adbd` 後改為輪詢重連至 `uid=0` 穩定在線，並為 `adb reverse` 增加最多 4 次自動重連重試。
- **MuMu 12 V5 多屏下 SocksDroid 未自動開啟 VPN**：有 Root 權限時改為直接啟動 `net.typeblog.socks/.SocksVpnService`（含 `BootReceiver` 兜底）並透過 `26.26.26.1` 網卡驗證隧道生效，不再受限於主屏 `uiautomator` 抓不到獨立屏視窗的問題；免 Root 路徑改以 `--display 0` 啟動再自動撥開開關。

### Removed

- **精簡掉實機表現不佳的宿主機進程代理（Proxifier / Netch）**：實測 Proxifier 不管 UDP 導致 MM `203`、Netch 實機易出現 `代碼 3` 且需額外安裝驅動；工具箱介面現精簡為已實機驗證穩定的 **方案一（推薦：MuMu Root 一鍵透明代理）** 與 **方案二（免 Root 通用：SocksDroid 一鍵全自動代理）**。

---

## [v1.0.0-rc.61] - 2026-12-24

### Added

- **方案二（SocksDroid）全自動一鍵配置與 VPN 開關**：
  - 支援雙路徑自動寫入 SocksDroid 的 `Ephemeris` 設定（`127.0.0.1:<宿主機端口>`、`DNS 8.8.8.8:53`、`Connect on Boot = true` 及分應用包名）：有 Root 時直接寫入 `profile.xml` 並預授 `ACTIVATE_VPN` 權限；無 Root 時透過 `uiautomator` + `adb input`（相容 MuMu 12 多屏視窗）自動填表並嘗試撥開 VPN 開關與確認授權視窗。
  - 工具箱方案二卡片新增 3 檔分應用模式切換：**僅 MM + Google**（預設）、**繞過 FGO 國服**（Bypass Mode 排除 `com.bilibili.fgo` / `com.bilibili.fatego`）、**全模擬器**，以及「**自動開啟開關**」核取項。

### Fixed

- **MuMu 12 V5 Root 權限探測與執行引號修復**：
  - 補強 `detect_adb_root_mode`：除 `id` 與多路徑 `su`（`/system/xbin/su`、`/system/bin/su`、`/sbin/su`、`/vendor/bin/su`、`/su/bin/su`、`/debug_ramdisk/su` 及 `-c` / `0 sh -c` / `root sh -c` / 管道回退）外，自動嘗試 `adb -s <serial> root` 並重連，解決 MuMu 12 V5 已在「開發者選項 → Root 權限」開啟卻仍提示找不到 Root 的問題。
  - 統一 `run_adb_root_shell` 為單參數單引號轉義執行，並將 Root 探測提前到建立 `adb reverse` 之前，避免 `adb root` 重啟 `adbd` 沖掉反向隧道；失敗時於提示中輸出完整探測診斷細節。

---

## [v1.0.0-rc.60] - 2026-12-23

### Added

- **工具箱免宿主機 TUN · 三種替代一鍵代理方案**（解決 Windows 全局 TUN 虛擬網卡導致的流量斷斷續續問題，同時讓 MuMu 12 內《MementoMori》等 Unity/gRPC 遊戲穩定走代理）：
  - **方案一（宿主機進程級代理）**：新增 `toolkit.setup_host_process_proxy`，自動偵測宿主機本地代理端口並一鍵生成 **Proxifier `.ppx`** 與 **Netch 進程模式 `.txt`** 規則，僅劫持 MuMu/雷電/藍疊進程走代理、宿主機其餘流量保持直連；若本機已安裝對應軟體會自動寫入規則並拉起。
  - **方案二（ADB 反向隧道 + 免 Root 輕量透明代理 App）**：新增 `toolkit.setup_vpn_app_proxy` 與 **SocksDroid**（`net.typeblog.socks`，~790KB 開源 APK）一鍵安裝預設，自動建立 `adb reverse` 並安裝/拉起 SocksDroid（宿主機免開 Allow LAN、免開全局 TUN）。
  - **方案三（MuMu Root 一鍵透明代理，零 VPN 彈窗）**：新增 `toolkit.root_tproxy`（支援 `enable` / `disable` / `status`），透過 `adb reverse` + 自動下載快取的 `sing-box` Android 核心 + 獨立原子 `iptables` 鏈（`EPHEMERIS_TPROXY`）實現透明轉發，支援按 UID 僅接管 MementoMori/Google 或全模擬器流量、可選 UDP/53 DNS 防污染劫持，並支援一鍵徹底還原。
- **工具箱環境狀態增強**：`toolkit.env_status` 新增模擬器 Root 權限、Root 透明代理運行狀態與 SocksDroid/SuperProxy 安裝狀態偵測。

---

## [v1.0.0-rc.59] - 2026-12-23

### Changed

- **MementoMori 预览的 ROI 框**：收菜实时画面上的框此前把所有页面的锚点画在一起，长说明文字换行成色块盖住画面，禁区也不分场景（关卡弹窗的「＋」画在大厅上）。现在只画当前场景的框，标签缩成一行短名并省略超出部分，禁区按页面筛选并改用淡红色块、不写字；下方红点清单跟随实时帧，不再停在收菜前的诊断结果。
- 不再绘制 `lobby_vip_free`：没有收菜步骤使用它，矩形落在图标之外并与「每月累計簽到」重叠。
- 零花钻护栏不受影响：禁区仍在所有页面全程拦截点击，这里改的只是显示。

## [v1.0.0-rc.58] - 2026-12-23

### Fixed

- **MementoMori / PCR 收菜的客户端超时**：界面对收菜请求只等 10 分钟，14 阶段的实机收菜约需 14 分钟，界面先报超时而守护进程仍在执行。现等待 45 分钟。
- **全局急停（F12）对收菜无效**：急停请求与其它请求一样排在收菜请求之后，且 `mm.daily_harvest` / `pcr.daily_harvest` 未接取消信号。现收菜请求脱离读循环执行，急停、`process.stop_all`、关闭守护进程都会让收菜在下一次点击前停下（含定时任务触发的收菜）。
- **收菜期间画面不刷新**：守护进程现在把收菜过程中截到的帧以 `event.harvest_frame` 推给界面（最多约每 0.8 秒一帧，复用收菜自身的截图，不另开设备连接），MM 页实时显示画面、阶段、进度与最后一次点击位置。
- **ROI 框与 FGO 不一致**：MM 预览此前把所有页面的锚点一次性画在当前画面上。现只显示当前场景的热区，由界面用与 FGO 仪表盘相同的画笔绘制，可开关。

### Changed

- 同一设备同时只允许一个收菜任务；收菜期间对该设备的 `mm.inspect` 返回 `DEVICE_BUSY`。

### Known

- MuMu 在 Android 焦点从其它 display 切回 MementoMori 所在 display 时会自行还原并前置该应用窗口，Ephemeris 无法可靠阻止（实测事后还原不可靠）。窗口可以最小化后台执行，前提是收菜期间不操作 MuMu 的其它窗口。

## [v1.0.0-rc.57] - 2026-12-23

rc.56 的实机反馈：活动签到领完奖励后没有点右上角 X 退出，接下来两个阶段（高速战斗、礼物箱）的点击全落在弹窗上，11 次点击后中止。根因不是识别错，而是**时序**——前置清理凭领取过渡中的一帧「看起来干净」的画面就宣告已到大厅，随后弹窗带着置灰按钮回来了。

### Fixed
- **活动签到弹窗改为按优先级处理**：金色且无价格的「領取」→ 领取；「領取」区带钻石图标 → 零花钻护栏（只关闭、不点击）；其余 → 点右上角 X 关闭。每一轮都重新判定，所以「领完又回来」的弹窗会被关掉，而不是被当作已消失。
- **前置清理要连续两次稳定检查都干净**才宣告完成，每轮存一帧证据（`mm_debug/mm_preflight_<ts>_r*.png`），下次不必再靠推断还原现场。
- **每个阶段开始前重新截一张稳定帧判定**，发现遮挡底栏的弹窗先清理，不再把上一阶段留下的旧帧当作现状。
- **阶段失败后的复原改为逐步验证**：关闭 → 检查 → 仍有弹窗就换下一个键，回不到可导航画面则中止并留证，绝不带着弹窗进入下一阶段。
- **登入签到只在真的出现奖励弹窗时才点关闭**，不再固定盲点。
- **领取次数上限变成真护栏**：超过上限强制关闭弹窗，不再重复点「領取」。

### 测试
- 新增测试专用 `ScriptedMmDriver`（状态机，支持 transient 状态），5 个受影响的收菜测试改为按「点一下 → 画面变成什么」描述，不再依赖实现内部截图了多少次；可在测试里重现「领取 → 一帧干净过渡 → 弹窗带着置灰按钮回来 → 点 X」这个真实时序。
- Linux 198 项 / Windows 196 项测试全部通过。

### 已知未做 / 代价
- 活动签到「先选中带『可領取』角标的那天再領取」仍未做（缺选中态素材，等下一个可领日采集）。
- 每阶段开头多一次稳定等待（大厅 Live2D 每次约 2.5 秒），14 阶段实机约多 35 秒以上。
- 购买类/强化/升级任务与商店白名单购买不在本版。

---

## [v1.0.0-rc.56] - 2026-12-23

rc.55 实机跑出来的问题集中修复：塔扫荡根本没执行、任务奖励与活跃度宝箱没领、遇到「系統錯誤」就整个跑偏。

### Fixed
- **无窮之塔扫荡**：rc.55 点「掃蕩」后弹出「自動掃蕩」确认框，但流程里没有确认这一步，后面的点击全落在静止的弹窗上，塔一次都没扫。现在是「选已通关层 → 掃蕩 → 确认一次（滑块默认拉满当日剩余次数）→ 点弹窗外左侧空白关掉战利品」。次数用完时「掃蕩」点了没反应，按钮保持可见，所以该步容忍无变化，确认步骤随之跳过。
- **任务奖励**：rc.55 只找「全部领取」（实际不存在），现在扫描每一行的金色「領取」逐行领，已领取/未达成是暗色不会被点；每日与每週两个页签都处理；领完点一次活躍度宝箱（一个可领宝箱会领掉所有已达标的，其余只弹只读的「確認獎勵」），弹窗统一点外侧空白关闭。
- **好友点数今天已收完**：「全部領取/贈送」置灰时点了无变化，之前被判失败（连续两次会中止整个收菜），现在容忍无变化。

### Added
- **会话恢复**：识别「系統錯誤 — 請檢查網路連線（代碼 3）」弹窗与标题画面（「TAP TO START」）。遇到时自动关闭弹窗、点 TAP TO START 重新登入、等回到游戏画面、清理登入弹窗，然后把被打断的阶段重试一次；重试后仍被打断才记失败。收菜开始时游戏停在这两种画面也会先恢复。识别规则在 201 张真机截图上验证零误判。
- **MM 收菜页定时刷新**：「定時刷新」开关与 2/3/5/10/30 秒间隔（默认开、5 秒），只在切到该页时刷新，收菜或手动诊断进行时暂停，切换装置立即刷新；预览图取诊断图与收菜前图中更新的一张。
- 新增 11 个锚点：塔确认/关结算、任务逐行/宝箱/每週页签、外侧空白点击、系統錯誤关闭、标题开始（共 71 个）。

### 已知未做
- 活动签到「先选中带『可領取』角标的那天再点領取」：缺选中态素材，等下一个可领日采集后再做。
- 界面里「無窮之塔掃蕩 1/2/3 次」下拉现在不起作用（一次确认扫完当日全部），下版移除。
- 购买类/强化/升级任务与商店白名单购买不在本版。

---

## [v1.0.0-rc.55] - 2026-12-22

> **注意**：rc.53 与 rc.54 的 CI 均未通过、未发布 Release，请使用 rc.55（rc.53 的功能说明见下）。

rc.54 的 Linux/Windows 测试都只失败在插件里的一条既有测试：`dismiss_style_and_conditional_taps_tolerate_a_screen_that_does_not_change` 的期望名单没有同步 rc.53 新增的「容忍无变化」锚点（`adventure_idle_bag` 等）。

### Fixed
- **测试名单同步**：新增的条件类点击（挂机钱袋、关卡节点、活动图标、泉「自動遠征」与派遣确认、洞窟「跳過」与「前進」、每月簽到「取消」）与计划函数 `anchor_tolerates_no_change` 保持同一份名单。
- **4 个锚点中心与真机点位对齐**：`adventure_idle_bag`（中心 (960,745) → 真机有效点 (800,690)）、`lobby_monthly_signin` (170,345)、`lobby_event_signin` (175,640)、`lobby_world_reward` (396,222) 都按今天真机点击成功的位置重设，禁区重叠复核 60 个锚点 0 处重叠。

### Added
- **确认类步骤的依赖护栏**：扫荡确认、洞窟「前進」、泉派遣「遠征」是盲点固定锚点；上一步没有让画面变化（说明弹窗没打开）时不再点，改为记录并跳过，避免点到背后的页面。`stage_sweep` 的「掃蕩」同时改用字形模板定位（与塔楼/公会讨伐同款石质按钮）。
- 新增 2 个测试：确认类步骤名单、弹窗未打开时不点扫荡确认。

---

## [v1.0.0-rc.54] - 2026-12-22

> **注意**：rc.54 的 CI 同样未通过（插件的一条既有测试名单未同步，见 rc.55），未发布 Release；请使用 rc.55。

### Fixed
- **金色按钮扫描定位加固**：滑动窗口扫描原来只看整个窗口是否「像金色」，横跨「暗色按钮 + 浅色行背景」的窗口会平均成金色（rc.53 的合成测试复现，6 个误报窗口）。现在窗口的**内核（中间 60%）**也必须是金色：混合窗口的内核仍是暗按钮，被排除。真机「世界獎勵」帧上仍命中可领档位，聚类中心 (1461,599) 与真实按钮 (1463,607) 吻合；已领取/未达标的暗按钮与礼物箱置灰页零命中。

---

## [v1.0.0-rc.53] - 2026-12-22

> **注意**：rc.53 的 CI 未通过（`the_gold_scan_finds_the_claimable_tier_and_ignores_dim_ones` 失败），未发布 Release，请使用 rc.54。

按 2026-12-22 实机探测补齐 6 个收菜任务（共 14 个，均可在控制台单独勾选），并把时空洞窟、主线扫荡、祈愿之泉派遣的真实弹窗流程写进规划。

### Added
- **每月簽到 / 活動簽到 / 世界獎勵**（大厅图标入口）：金色「領取」才点，置灰或领取区检出钻石图标即跳过（活动结束时图标消失，打开步容忍无变化）；世界獎勵按档位扫描金色「領取」，最多 3 档，底部「關閉」退出。
- **掛機獎勵**：冒险页点钱袋 → 「報酬領取提示」金色「領取」（无取消键、无二次确认、不含钻石），每次收菜领一次。
- **主線掃蕩**：地图节点 → 「掃蕩」→ 「自動掃蕩」确认（次数默认拉满）→ 结算关闭后**直接回大厅**，不在画面中部连点（避免点到背后的地图节点；结算弹窗的实际关闭方式尚未实测确认）；「＋」买次数新增禁区。确认类步骤（扫荡确认、洞窟「前進」、泉派遣「遠征」）新增**依赖护栏**：上一步没有让画面变化（弹窗没打开）就不点，不再盲点背后页面。
- **時空洞窟跳過前兩層**：沙漏 → 「跳過」弹窗「前進」→ 两个「獲得道具」→ 神秘攤販（全是钻石价，只点「離開」）→ 返回；第三层的路线选择与战斗不做。
- **祈愿之泉派遣**：领取后点「自動遠征」→ 弹窗「遠征」（6 小时倒计时）；派遣后出现的金色「高速遠征」是花钻加速，绝不点。
- 运行器：金色按钮预点探针（固定位置）、`locate_gold_button` 扫描定位、`COMPLETED_EMPTY` 判定区分「本阶段真领到了」与「全空」，空领取后不再误点奖励弹窗的关闭键。
- 禁区按 id 合并到旧的 `mm_anchors.json`（此前只在禁区列表为空时才补默认值，旧文件拿不到新禁区）。

### 尚未实测
- 世界獎勵逐档领取后列表重排；活动签到从大厅图标打开（页面加载约 10–12 秒）；泉派遣后的完成态领取按钮；洞窟跳過在「今日已用」时是否整段空操作；占位页（幻影神殿、巔峰競技場）无任何点击。

---

## [v1.0.0-rc.52] - 2026-12-22

新增《超異域公主連結☆Re:Dive（台服 So-net）》基础插件与跨游戏可视化坐标捕获工具，并加固 MuMu 12 同游戏多虚拟屏活体 `nemu_ipc` 探测。

### Added
- **公主連結 Re:Dive 台服基础插件（`game-pcr-tw` / `pcr-daily-routine` / `ephemerisd::pcr_runner` / `core-ipc` / `ephemeris-cli`）**：
  - `game-pcr-tw`（`tw.sonet.princessconnect`，`MIT OR Apache-2.0`）：预设台服 `1920x1080` 16:9 锚点模板（`~/.ephemeris/pcr_tw_anchors.json`，默认 `calibrated = false`）、4 大硬禁区（底栏「轉蛋」、顶栏「寶石儲值 +」、「寶石回復體力 +」、「寶石購買瑪那 +」）、只读视觉诊断 `inspect_pcr_frame` 与 BFS 界面导航图。
  - `pcr-daily-routine`：8 阶段零花宝石日常规划（公會小屋全部收取、戰隊點讚領體力、探索經驗/瑪那掃蕩、聖跡/神殿調查掃蕩、地下城一鍵跳過、雙競技場時間報酬、每日任務、禮物箱），硬锁 `allow_jewel_spend = false` 并挂载宝石防误触守卫。
  - 完整打通 `AppDisplayHint::PCR_TW`、`pcr.*` 6 个 RPC 接口、`pcr-daily-routine` Cron 调度与 `ephemeris-cli pcr inspect / harvest / anchors {show, set, mark-calibrated, reset}` 子命令（含前置登入/公告弹窗自动清理与 8 轮 Fail-Closed 中止）。
- **跨游戏可视化坐标捕获与更新工具（`tools/coord-picker.html`、`tools/capture-game-calib.ps1`、`device.capture --game`）**：
  - 单文件离线 HTML5 坐标捕获工具：支持多图拖入与 `Ctrl+V` 贴图、任意 16:9 自动归一化 `1920x1080`、内置 PCR TW / MementoMori / 自定义模板、导入现有 `*_anchors.json` 增量更新、拖拽画框、像素放大镜（RGB/Luma/Sat）、禁区碰撞预警，以及一键导出 `*_anchors.json` / Diff / `ephemeris-cli` 批量命令 / Rust `LogicalRect`。
  - 统一 Windows 抓图脚本 `capture-game-calib.ps1`（支持 `-Game pcr|mm|fgo|custom`），配合 `ephemeris-cli capture --game` 按虚拟屏自动抓 1080p 帧，并已打包进 Windows 发布 ZIP。

### Fixed
- **MuMu 12 同游戏多虚拟屏活体探测（`core-hal::app_display` / `MuMu12Driver::bind_app_display`）**：
  - 同时解析 `mTopFocusedDisplayId=` 与 `mFocusedDisplayId=`，返回按优先级排序的全部候选虚拟屏列表。
  - `bind_app_display` 优先在全部候选屏中探测活着的 `nemu_ipc` 会话，自动跳过 `nemu` 失活的幽灵残影屏（如旧 `display 3` 返回 `rc=4`），直接绑定活跃游戏窗口（如 `display 5`）。

---

## [v1.0.0-rc.51] - 2026-12-22

rc.50 第二轮实机（15:20）在第 2 阶段中止：礼物箱当日奖励已领完，置灰的「全部領取」被点两次（画面零变化）判失败，复原又把礼物箱右上角的「？」帮助按钮当成关闭键点开了「指南」页，好友阶段在这张已渲染的白页上按加载页规则干等 45 秒后成为第二个失败，触发「连续 2 阶段点击无效」中止（共 11 次点击）。本版把「无可领取」变成一等公民结果，并修好复原路径。

### Fixed
- **礼物箱「已领取」不再失败**：新增金色按钮专用探针 `is_gold_button_active`（比旧探针严格：暖色占比 ≥0.60 且亮度 115–220；真机实测可领 156/0.78、置灰 82/0.35，模板定位 ±10px 抖动下稳定）。只对金色系按钮生效（现阶段礼物箱「全部領取」；石质按钮好友/扫荡维持不探针策略）。置灰 → **点击之前**就把本阶段标为 `COMPLETED_EMPTY`（無可領取獎勵）：不算失败、不计点击、后续「关闭奖励弹窗」步自动跳过，不再出现「点 2 次零变化 → 失败 → 中止」。
- **礼物箱复原不再点「？」**：礼物箱右上角是帮助图标（点开「指南」页），三处路径——导航图退出边、前置清理、阶段失败复原——全部改走底部石质「關閉」（实测该按钮 x830–1090/y921–999，与 `dialog_close` 锚点中心 (959,960) 对齐）。
- **「指南」页不再被当加载页**：加载页判定增加亮度标准差上限（≤15）。真加载页近乎纯色（实测 std 7.8–8.5），指南页有文字行（std 52.7、中位 252/平坦 0.84 与加载页相同，旧规则区分不了）；真加载页的 45 秒慢加载保护不变。

### Added
- 新增 3 个测试：礼物箱空领 → `COMPLETED_EMPTY`（置灰按钮不被点击）、打开的礼物箱前置清理走底部關閉（首击命中 (959,960) 而非右上角）、加载页判定区分指南页（std 门槛）。
- 插件端 2 个测试：金色探针四色判别（金/暗棕/石灰/象牙）、礼物箱退出边 = `dialog_close`。

### 架构决策（记录于 feature.md `MM-SCRIPT-01`）
- 收菜步骤脚本化立项：流程步骤从 `plan_daily_harvest` 硬编码外置为版本化 `mm_flows.json`（只引用锚点键名，不写裸坐标）；禁区/零花钻/fail-closed 校验留在核心。设计定稿待 rc.51 实机验证后实现。

---

## [v1.0.0-rc.50] - 2026-12-22

rc.49 首次实机收菜验证（8/9 阶段、63/75 次点击）暴露四处问题，与登录后「活动签到」弹窗适配合并为本版。高速战斗（`需要 0` 放行）、礼物箱、祈愿之泉、古竞技场 5 场与任务领取在本轮已走通。

### Fixed
- **石质按钮被「置灰探针」静默跳过**：好友页「全部領取/贈送」、塔楼与公会讨伐的「掃蕩」都是浅灰石质按钮（实测饱和度 0.05–0.09），模板明明匹配到（得分 0.95–1.00），颜色探针却判为置灰跳过，且该路径不写日志——好友页因此整轮没有领取。现在模板命中的按钮直接按（真置灰的标签得分 0.46 < 阈值 0.55，本来就不会命中）；固定锚点的探针保留并补日志。
- **空白加载页被误判为「好友彈窗」**：塔楼页面 21 秒未渲染完成时，边缘亮度命中好友页规则，恢复流程对着空白页点 X。新增「未渲染页面」判定（内容区亮度 ≥240 且几乎无变化 → Unknown；实测空白页 253/std 3.2，好友页 191/32）。
- **页面加载超时 20s → 45s**：实机最慢一页 21.6s 仍未完成，其他页 4–14s。
- **模板未匹配的按钮先等 6 秒**：按钮可能只是还没渲染出来（服务器填充的面板）；等待期间出现则按新位置点击，等不到才跳过，并存 `mm_skip_*` 证据截图（每轮 ≤8 张）供下次排查。高速战斗弹窗的「取消」维持只查一次（该弹窗本就没有此按钮）。

### Added
- **登录后的「活动签到」弹窗适配（佳節簽到獎勵等）**：新增画面状态 `EventSignInModal` 与锚点 `event_signin_claim`（1525,877,260,78，按真机截图实测）。前置清理认出该页后：领取区无钻石图标且按钮为金色 → 点「領取」（最多 3 次，按钮变灰即止）→ 点右上 X 关闭；领取区检出钻石图标则只点 X（计入花钻拦截）。页内「1000 钻石」是奖励图标，不在领取区内。前置清理轮数 8→10。
- 新增 6 个测试：活动签到分类（金/灰/任务/礼物箱互不误判）、活动签到领取→关闭整流程、钻石拦截只点 X、空白加载页非好友页、迟到按钮等待与缺失按钮跳过、好友石质按钮被按下（复现 rc.49 的静默跳过）。

### 尚未实测
- 点「領取」后游戏的反应（奖励弹窗/动画）；多日可领时一次点击领多少；「掃蕩」点下去后的二次确认与结算弹窗。这些等下一轮实机收菜确认。

---

## [v1.0.0-rc.49] - 2026-12-22

修复 rc.48 的 CI 失败（`v1.0.0-rc.48` tag 对应的构建未通过、未发布 Release，本版取代它；功能说明见 rc.45 与 rc.48）。

### Fixed
- **模板匹配的粗搜改为保留 8 个候选位置**：模板只比对内部之后（rc.48），小号标签在复杂背景上的粗搜峰值会偏离真实位置约 5px，超出 ±3px 的精修范围而漏判（rc.48 的 2 项测试失败）。现在每个候选都做精修再取最高分。在 36 张真机截图上复核：该命中的全部命中且位置正确，无关页面的最高分与修改前相同，没有新增误报。
- 「戰鬥開始」「跳过」两个模板的匹配阈值提高到 0.70 / 0.60：前者与高速战斗弹窗的「高速戰鬥」共用「戰鬥」二字，在该弹窗上可得 0.61；后者在页面装饰上可得 0.46。两者都取自用户截图，尚未在真机上验证。

---

## [v1.0.0-rc.48] - 2026-12-22

> **注意**：rc.48 的 CI 未通过（2 项测试失败），未发布 Release，请使用 rc.49。

修复 rc.47 的 CI 失败（`v1.0.0-rc.47` tag 对应的构建未通过、未发布 Release，本版取代它；功能说明见 rc.45），并在发版前用 36 张真机截图复核了模板匹配。

### Fixed
- **rc.47 的失败项**：`fountain_dispatch_all`（祈愿之泉「一鍵派遣」，游戏里没有这个按钮）的锚点中心落在重新标定的「商城」禁区内。已删除该锚点；43 个锚点中心全部在 5 个禁区之外。
- **模板匹配改为只比对裁剪图的内部**（去掉外圈 4px）：外圈的局部对比度取决于裁剪图之外的像素，同一个按钮换个背景、或搜索窗切到按钮边缘时，得分会骤降（复刻实测：「需要」0.81→1.00；搜索窗偏 2px 时「取消」0.37→1.00）。同时修正命中中心的换算（此前会固定偏向右下 4px）。
- **古竞技场的「挑戰」与祈愿之泉的「全部領取」改用各自的模板**：竞技场的是小号深色按钮，用塔楼的「挑戰」模板只得 0.24；祈愿之泉的是金色按钮，用礼物箱的「全部領取」只得 0.61。这两处此前会因「找不到按钮」而整段跳过，是收菜不成功的原因之一。真机截图上：竞技场三行对手 0.95–0.99（阈值 0.65），祈愿之泉 0.997。
- 删除已无按钮使用的塔楼「挑戰」模板：流程不点它，塔层未选到已通关层、画面上没有「掃蕩」时整个扫荡步骤直接跳过，不会误开战。

### 尚未实测
- 「戰鬥開始」「跳过」两个模板取自用户提供的截图（校准时没有进入战斗画面），在真机上的得分要等第一轮实机收菜才能确认。

---

## [v1.0.0-rc.47] - 2026-12-22

> **注意**：rc.47 的 CI 未通过（1 项测试失败），未发布 Release，请使用 rc.49。

修复 rc.46 的 CI 失败（`v1.0.0-rc.46` tag 对应的构建未通过、未发布 Release，本版取代它；功能说明见 rc.45）。

### Fixed
- 重写后的收菜计划里有 4 处 `format!(...)` 标签直接作为 `&str` 参数传入（高速战斗、塔扫荡、竞技场、任务领取的「第 N 次」），编译报 `expected &str, found String`；改为传引用。仅编译问题。

---

## [v1.0.0-rc.46] - 2026-12-22

> **注意**：rc.46 的 CI 未通过（编译错误），未发布 Release，请使用 rc.49。

修复 rc.45 的 CI 失败（`v1.0.0-rc.45` tag 对应的构建未通过、未发布 Release，本版取代它；功能说明见下方 rc.45）。

### Fixed
- 新版 clippy 的 `chunks_exact_to_as_chunks`：模板匹配里固定 4 字节分块改用 `as_chunks::<4>()`（共 3 处，含测试）；测试里的图案生成改用 `is_multiple_of`，避免同类的 `manual_is_multiple_of`。仅静态检查问题，无行为变化。

---

## [v1.0.0-rc.45] - 2026-12-22

> **注意**：rc.45 的 CI 未通过（clippy），未发布 Release，请使用 rc.49。

MementoMori 收菜按真机逐页核对后的实际界面重做：修正锚点与禁区，按钮改用图片模板定位，所有花钻处加二次确认框护栏（`MM-CALIB-01` / `MM-FLOW-01`）。

### Fixed
- **按真机逐页截图重新校准锚点**（导航 6 个页签、礼物箱/好友/祈愿之泉「全部領取」、任务「領取」、`modal_close`、公会讨伐卡片、试炼卡片原本就准，未改动）：
  - 大厅入口 `lobby_gift_box` / `lobby_friends` 右偏约 100px（原先点到「公告」），`lobby_missions` 位置完全错（任务入口在大厅右下，不是屏幕顶部）；
  - `adventure_fast_battle_open` 右偏 66px；`guild_raid_sweep` 右偏 129px（落在掃蕩与挑戰两个按钮之间）；`arena_challenge_open` 竖向偏 51px；`back_button` 偏 42px。
- **禁区按真机重新标定，并修复一个互相打架的问题**：旧的「商城」禁区压在**礼物图标**上（礼物 x≈1482，商城实际在 1336），把礼物箱锚点改对后会被规划阶段拦下；「钻石加号」禁区也偏离了实际的加号位置。现为 5 个禁区（召喚页签、商城、大厅钻石加号、子页右上钻石加号、精选组合）。
- **流程按实际界面重写**（游戏里不存在的按钮不再点）：
  - 冒险页没有自动战斗宝箱/领取收益，只确认页面；公会资讯页没有「簽到」按钮（进入公会页即完成每日「公會簽到」任务）；祈愿之泉没有「派遣」；任务页只有逐行「領取」，改为逐行领取最多 3 次；
  - 礼物箱右上角是「？」帮助按钮，改点底部「關閉」；高速战斗弹窗没有 X，只有「取消」；
  - **无尽之塔**：最高开放层只有「挑戰」，先选下一层已通关层（点 (285,717)）才出现「掃蕩」，原计划在最高层上点「掃蕩」位置会点到「挑戰」开战；
  - **古竞技场没有扫荡**：改为 挑戰（底层对手）→ 戰鬥開始 → 战斗画面出现后点「跳过」→ 关结算。
- **等待页面加载上限提高到 20 秒**（古竞技场点开后实测约 8–11 秒才出对手列表）；持续动画的页面（大厅立绘）加载完成 2.5 秒后即视为已稳定，不再因「两帧差异 ≥ 1%」等满上限。

### Added
- **按钮图片模板匹配（`core_vision::GlyphTemplate` / `find_glyph`，`ephemerisd::mm_templates`）**：12 个按钮标签模板（`crates/ephemerisd/assets/mm_templates/`，约 150KB）。按**局部对比度**匹配标签笔画而不是整块按钮——实测整块灰度相关会把「掃蕩」认成「挑戰」（0.92），改为字形 + 去底纹后，标签在画面上时得分 0.63–1.00，其余画面最高 0.48；粗搜（半分辨率）+ 精搜（全分辨率 ±3px）。
  - 领取/掃蕩/挑戰/取消/關閉/戰鬥開始/高速戰鬥等按钮在点击前先在估算位置附近定位，位置偏差 > 60px 时改用模板位置；**找不到则跳过该步**（按钮已用完/置灰/不在该页），不再盲点估算坐标。
  - 战斗中的「跳过」按钮：点「戰鬥開始」后最长等 90 秒轮询该按钮再点。
- **花钻二次确认框护栏（`gem_cost_state`）**：游戏里任何花钻处都会弹出「需要 N / 取消 / 確定」确认框。每步点击前检查最近画面：读到「需要」行且第一个字符不是确认的 `0` 就判定为付费——**只点「取消」**，本阶段以 `BLOCKED_GEM_COST` 结束（不算失败、不计入连续失败）。
  - 只有「需要」行首位恰为 `0` 且其后无其他字符才算免费（`需要 0` 的每日免费高速战斗）；`需要 3,000` 的首位是 `3`，即使后面有零也判付费；读不出一律按付费处理（fail-closed）。
  - 旧的「在 ROI 内检测钻石图标」护栏对高速战斗弹窗无效：该弹窗的「需要」行始终带钻石图标。
- 回放驱动 `MockReplayDriver::with_advance_on_tap()`（rc.44）之外，新增模板匹配、模板映射、付费确认框、计划流程的单元测试。

### Known limits
- **全流程仍未在真机上完整跑过**。实测只覆盖导航与选层；以下步骤的界面由用户截图/描述得出，未亲手点击验证：掃蕩（公会讨伐、无尽之塔）点下去后是否有二次确认或结算弹窗、古竞技场战斗/结算画面、「跳过」按钮模板（取自用户截图放大至 1080p，匹配阈值放宽到 0.50，找不到时该步跳过）。
- 「0」字形与「需要」标签只在同一版本字体下验证；游戏换字体需要重新采集模板（见 `assets/mm_templates/README.md`）。
- `calibrated` 仍为 `false`：需要先跑一轮实机收菜确认各步后再标记。
- 首次实机跑：开始前不要手动操作模拟器，也不要开关游戏。
- 本机无 MSVC，未本地编译，以 CI 为准。

---

## [v1.0.0-rc.44] - 2026-12-21

MementoMori 实机收菜按「页面是否真的加载好了」推进，而不是固定睡一会儿就盲点（`MM-02`）。

### Fixed
- **每次点击后等页面加载完成再判断（`mm_runner::wait_for_settled_frame`）**：
  - 实机复盘：2026-12-21 22:22 的实机收菜 34 次点击里约一半「画面无变化」，rc.43 的复核在 5 次连续无变化后中止。MementoMori 的子页面要加载数秒，加载期间是一整页空白米色加 `Loading`（实测公会页点击后 2.5 秒仍是该画面），而收菜计划只固定等待约 0.8–1.2 秒，随后就在没加载好的页面上继续盲点。点「关闭窗口 X」之所以准，是因为它不依赖页面加载。
  - 现在每次点击后轮询截图，直到画面不再是加载页/黑屏且连续两帧基本一致（变化 < 1%），最长等 10 秒。「加载页」按内容区的亮度与平坦度识别（实测：加载页平坦像素占比 0.87，大厅 0.11–0.15，标题画面 0.17；阈值 0.80 且中位亮度 ≥ 225，深色遮罩弹窗不会被误判）。
- **区分「该变没变」与「本来就不该变」（`MmTapAction::tolerate_no_change`）**：关闭弹窗（`modal_close` / `reward_dismiss_tap` / `back_button`）和「确认位于某页」（`nav_*`）在没有弹窗/已在该页时画面不变是正常的，不再算失败。其余点击没变化会先**重试一次**（带钻石护栏的按钮不重试）。
- **失败只废掉一个阶段，不再整轮中止**：某步重试后仍无变化、或页面 10 秒未加载完，该阶段标记 `FAILED_NO_EFFECT`，保存失败前后两张截图到 `~/.ephemeris/mm_debug/mm_fail_*_before/after.png`（每轮最多 6 组），若不在大厅则尝试关弹窗并返回主页，再继续下一阶段；**连续 2 个阶段失败**、持续黑屏或无法截图才整轮中止（取代 rc.43 的「连续 5 次点击无变化」）。
- 带护栏的按钮复用上一步已稳定的画面做钻石/置灰判断，少一次截图。

### Added
- `MockReplayDriver::with_advance_on_tap()`（仅测试用）：点击时才翻到下一帧，用来模拟「点击会换页」。
- 新增测试：加载页识别、等待穿过加载页、永不加载超时、点击有效/允许无变化/死按钮重试一次/带钻石护栏不重试/页面卡在加载、连续两个阶段失败后中止、每次点击都换页时完成。

### Known limits
- **子页面按钮锚点（领取、一键派遣、扫荡等）仍是估算值，未在对应页面上逐一核对**；`mm_anchors.json` 的 `calibrated` 仍为 `false`。本版保证的是「没点准时能看出来、有证据可查、不连累后面的阶段」，不保证每一步都点中。下一步要靠 `mm_fail_*` 证据截图或逐页实机截图校准。
- 每次点击多等约 2–3 秒（至少两次截图 + 轮询），70 步计划约 3–4 分钟。
- 「加载页」判定只用过一张实测加载画面；很稀疏的米色子页面可能被当作加载中，表现为该步等满 10 秒后失败（仅影响该阶段，并留有证据截图）。
- 阈值（稳定 < 1%、有效变化 ≥ 1.5%）依据有限样本，未在完整 9 阶段上验证。
- 本机无 MSVC，未本地编译，以 CI 为准。

---

## [v1.0.0-rc.43] - 2026-12-21

在 rc.42（MementoMori 登入簽到彈窗清理与聚焦屏优先）之上，补两类「画面不对了还继续点/继续记」的兜底：FGO 盘点遇到异常画面不再写进账本（`RC41-01`），MementoMori 收菜点击无效时不再连点到底还报成功（`MM-01`）。

### Fixed
- **FGO 盘点页面异常守卫（`live_runner::page_anomaly_reason`）**：rc.41 礼装盘点中途出现 3 页异常画面（`8x2` 共 16 格全未识别、滚动条读不到、滚动条跳到列表顶部，随后又回到原位），现有保护只拦「加载过渡」「筛选弹窗」等已知画面，这 3 页被当作数据写入账本，得到 887 件（含 36 条未知，期望 846）。
  - 判异常：整页无命中且未知 ≥ 3；网格列数不是 5 / 6；滚动条消失；滚动条相对上一个正常页突变 > 120px（正常单页步长 5–18px）。
  - 动作：不合并、不滑动，每 1.5 秒重截一次，最多 12 次（约 18 秒）；仍异常则中止本阶段、不写账本。单页识别（`single_page`）不启用；识别类两条规则在无特征包、以及「从者 + skip_materials」（底部种火/芙芙本来就全未知）时关闭，滚动条两条始终启用。
  - 已用 12-15 起所有历史盘点日志回放：命中的都是真异常（含 12-15 误扫非仓库界面写入的 26/45/45 件垃圾快照），唯一的正常扫描误报来源（从者 skip_materials 尾部）已排除。
- **MementoMori 实机收菜增加点击后复核（`mm_runner::run_mm_daily_harvest_checked`）**：
  - 实机测得 MementoMori 所在的虚拟屏编号会随游戏重启而变化（本次从 display 12 变成 13，旧屏消失），而 `adb input -d <旧编号> tap` 对不存在的屏仍返回成功，70 步收菜计划因此全部落空，却被记为「已执行 68/70、9/9 阶段完成」。`adb input -d <当前编号> tap` 本身经受控点击验证是有效的。
  - 现在实机模式：开跑前画面为黑屏则拒绝点击；每次点击后重新截图并与上一帧比较，黑屏、无法截图、或连续 5 次点击画面变化 < 1.5% 就中止并报错（Dry-Run 不受影响）。
  - 代价：每次点击多截一帧（约 1 秒），70 步计划多约 1–1.5 分钟。

### Known limits
- 本版只检测并中止，**没有**自动重新解析屏幕编号（rc.42 的聚焦屏优先只在开跑时选屏）；游戏在收菜/盘点期间被重开时任务会中止，需重跑。验收期间请勿开关游戏。
- 「连续 5 次无变化」与「变化 < 1.5%」的阈值依据一次受控点击（公會页面切换变化约 64%）和大页面切换的经验设定，未在完整 9 阶段收菜上验证，可能对少数本就不改变画面的点击偏严。
- 异常守卫与点击复核均未在真机上被触发过；筛选复位路径（rc.40/41）也仍未实机触发。
- 速度（每页约 9 秒，目标 < 5 秒）未处理，见 `TODO.md` `PERF-01`。
- 本机无 MSVC，未本地编译，以 CI 为准。

---

## [v1.0.0-rc.42] - 2026-12-21

修复 MementoMori 执行收菜动作时在第一屏「每月累計簽到彈窗」卡死的问题，优化 MuMu 12 多实例聚焦屏选择，并补齐 V3 多形态插件生态与插件仓库规划。

### Fixed
- **MementoMori 登入簽到彈窗识别与前置弹窗自动清理（`game-mementomori` / `ephemerisd::mm_runner`）**：
  - 根因：每日首次进入 MementoMori 弹出的全屏「每月累計簽到彈窗」覆盖底栏且无右上角 `X` 按钮（底中并排 `取消` / `領取`），`reward_dismiss_tap` 正好落在两按钮中间空白缝隙；同时 `mm_runner` 忽略了 `bottom_nav_visible == false`，直接开始点击被遮挡的 `nav_adventure`，导致第一屏卡死。
  - 新增 `MmScreenState::LoginBonusModal`（`登入簽到彈窗`）、`is_login_bonus_claim_active` 及标定锚点 `login_bonus_cancel`（`678, 922, 260×76`）与 `login_bonus_claim`（`992, 922, 260×76`），既有 `mm_anchors.json` 自动合并。
  - 新增实机前置弹窗清理循环 `clear_blocking_modals_before_hub`（最多 8 轮）：对 `領取` 先运行零花钻守卫（若检出钻石图标如付费補簽则拦截并改点 `取消`），确认免费有效时自动领奖并关闭提示，其余弹窗循环安全关闭锚点；清理后再用新大厅帧扫描红点；若 8 轮仍未露出底栏则 Fail-Closed 中止并留存调试截图。
- **MuMu 12 同游戏多虚拟屏优先匹配聚焦窗口（`core-hal::app_display`）**：
  - 解析 `dumpsys activity activities` 中的 `mFocusedDisplayId`，当同一游戏存在多个非 0 虚拟屏（如 MementoMori 同时在 display 3/5）时优先选中当前聚焦屏，仍保持 display 0 主屏优先与最小屏号回退。
- **元数据修正（`REPO-01`）**：将 `Cargo.toml` 中 `[workspace.package].repository` 修正为真实仓库地址 `https://github.com/InoriHimea/ephemeris`。

### Docs
- 新增 V3 多形态插件生态与插件仓库规划（[feature.md](feature.md) `FEAT-V3-01..06`、[TODO.md](TODO.md) `T6-01..T6-09`）：明确内置静态链接、不对社区开放动态库、确立 Tier 0 声明式 / Tier 1 Wasm Component (WIT) / Tier 2–3 OS 级隔离 IPC 四级信任体系。

---

## [v1.0.0-rc.41] - 2026-12-21

修复 rc.40 的 CI 失败（rc.40 的 `v1.0.0-rc.40` tag 对应的构建未通过、未发布 Release，本版取代它；功能说明见下方 rc.40）。

### Fixed
- **筛选前置检查不再额外截图**：rc.40 在扫描前多截了一帧来读「筛选」按钮，回放驱动的帧序列因此被整体错开一格，既有测试 `multi_page_scan_commits_ledger_and_exports_json_csv` 不再判定「已触底」而失败（Linux 与 Windows 两个 CI 均复现，其余 35/36 项测试通过）。现在检查直接使用扫描第 1 页本来就要截的那一帧；只有真正触发了「筛选复位」时才重新截取第 1 页。实机上每个阶段因此少截一次图。
- 检查改为在「回顶」之后进行，避免回顶过程中的画面重载影响判断。

---

## [v1.0.0-rc.40] - 2026-12-21

> **注意**：rc.40 的 CI 未通过（前置检查多截一帧导致 1 个既有测试失败），未发布 Release，请使用 rc.41。

盘点前置检查：游戏内残留的「筛选」条件会让扫描只看到被筛选后的列表，并作为「已完成」写入账本（`RC37-02` 根因 2，已于 2026-12-21 用 rc.39 实机验证）。

### Fixed
- **每次盘点前自动检查并清除游戏内「筛选」（`live_runner::ensure_in_game_filter_cleared`）**：
  - 实机复盘：rc.37（12-18）只扫到 429/841 件礼装，rc.39（12-21 上午）只扫到 369/841 件；两次扫描结束时的预览图里「筛选」按钮均为橙色（筛选生效），12-16 扫到完整 846 件时为蓝色。本人清掉礼装页签的筛选后用 rc.39 重扫，得到 846 件，与 12-16 快照逐项一致（ID、顺序、稀有度、锁定态），证明扫描器本身没有漏页。
  - 不要求游戏内筛选的阶段（礼装、纹章等）开扫前读取「筛选」按钮颜色（两处内部采样点，阈值经 38 张历史预览图复算）：橙色则打开弹窗，点「回到初始设定」再点「决定」，复核按钮变回蓝色后才继续，最多 2 次；清不掉则中止本阶段，不扫描、不写账本。读不出颜色只记录警告，不阻塞；非自动导航（用户手动驱动界面）时只告警，不改动界面。

### Added
- **盘点完整性校验**：库内礼装 / 纹章阶段（无游戏内筛选、无页数上限）识别数量低于页头 `当前/容量` 的 85% 时拒绝写入账本并报错，避免不完整快照覆盖好数据。从者（页头含经验卡）、灵基保管室（页头为格数）、限页扫描与单页识别不适用。
- **盘点日志增加传输路径与截图耗时**：「开始仓库盘点」行带 `transport=`，每页日志带 `截图=…ms`，用于区分 `nemu_ipc` 与 ADB 回退，定位 `PERF-01`。

### Known limits
- 「回到初始设定」按钮坐标取自从者 / 灵基保管室筛选弹窗的 12-15 调试帧；概念礼装页签的弹窗布局是否一致未经实机确认，首次触发复位时需检查日志 `[filter] 复位筛选`。
- 虚拟屏盘点仍约 11–13 秒/页（目标 < 5 秒），见 `TODO.md` `PERF-01`；本版仅加日志，不改速度。
- 灵基保管室扫描结束后「滚动回顶」可能未走完，只影响屏幕停留位置，不影响数据。
- 本机无 MSVC，未本地编译，以 CI 为准。

---

## [v1.0.0-rc.39] - 2026-12-18

修复 rc.37/rc.38 虚拟屏盘点中「滑动被吞 → 误判触底 → 只扫到一小段就写入账本」的数据丢失（`RC37-02`）。

### Fixed
- **`ScrollDeduplicator` 不再把「视口已明显移动但零新增行」计为空滚动（`core-vision::scroll`）**：
  - 实机复盘：rc.37 从者盘点在第 8 页遇到被吞的滑动（`vp_diff=0.026`、滚动条不动），第 9 页又只剩 1 行已提交的 `6x1` 页，连续 2 次零新增即被判为触底，在 16% 进度停止，只写入 48 件（实际约 341）。
  - 现在只有视口未明显移动时，零新增才累计为触底证据；真正触底（连续 2 帧静止）行为不变，新增回归测试覆盖「被吞滑动 + 已移动的残缺页」与「真触底」两种情形。

### Known limits
- 礼装只扫到 429/841 的根因未定：「步长翻倍」假设已被实机否定，需 rc.39 重扫后再看（见 `TODO.md` `RC37-02`）。
- 虚拟屏上 `adb input swipe` 仍会偶发被游戏吞掉（实机约 1/6）；本版只让扫描对此不再误停，没有消除吞滑动本身。
- 本机无 MSVC，未本地编译，以 CI 为准。

---

## [v1.0.0-rc.38] - 2026-12-18

修复 rc.37 多显示屏重定向后的严重性能退化（盘点从约 2.2 秒/页变为约 24.6 秒/页）。

### Fixed
- **虚拟屏截图优先走 `nemu_ipc`，不再一律 `adb screencap`（`MuMu12Driver::bind_app_display`）**：
  - 实测：`adb exec-out screencap -d <id> -p` 单次约 3.3 秒（设备端软件 PNG 压缩），每页盘点要截多帧；`nemu_capture_display` 仅约 15 毫秒。
  - 已用 `external_renderer_ipc.dll` 逐像素验证：**nemu 的 `display_id` 就是 Android 逻辑屏号**（nemu 2 ↔ FGO 屏，nemu 5 ↔ MementoMori 屏）。绑定虚拟屏时按该屏号开 nemu 会话并用一次真实抓帧验证；个别屏 nemu 不支持时自动退回 ADB。
  - 点击/滑动仍走 `adb input -d <逻辑屏>`（nemu 触控只作用于 display 0，且 MuMu V6 的 `touch_up` 本就会失败）。
- **ADB 截图回退改用原始像素**：不带 `-p` 的 `screencap` 输出 RGBA 原始数据（约 1.2 秒，对比 PNG 的 3.3 秒），解析 12/16 字节头并严格校验长度，格式不符时再回退 PNG。
- **缓存 ADB 序列号**：此前每次截图、点击、滑动都会先跑一次 `adb devices -l`（约 0.18 秒）；现在首次解析后缓存，ADB 命令失败时失效重取。
- **绑定失败不再污染驱动状态**：虚拟屏绑定只在确认有可用截图通道后一次性提交；失败时驱动保持原样（display 0），与 `transport` 文案一致。
- `transport` 现在会显示实际通道，如 `mumu12_nemu_ipc_display2 (FGO on com.bilibili.fatego)` 或 `mumu12_adb_screencap_display2 (…)`。

### Known limits
- 本机无 MSVC，未做本地编译；以 CI 与实机验收为准。
- 点击/滑动在虚拟屏上仍走 ADB（每次约 0.2–0.5 秒），与 rc.36 的行为一致。
- 同一 App 的 `ActivityRecord` 偶尔会在两个 display 下各出现一次，取编号最小者（与 `mTopFocusedDisplayId` 一致）。

## [v1.0.0-rc.37] - 2026-12-18

修复 MuMu 12「应用独立窗口」多显示屏模式下实时识别/盘点/点击落在安卓桌面的问题（rc.36 实测首跑即报 `auto-navigation did not reach the target warehouse screen`）。

### Fixed
- **MuMu 12 多显示屏：按游戏所在虚拟屏截图与操作（`core-hal::app_display` / `MuMu12Driver::bind_app_display`）**：
  - 根因：MuMu 12 V5/V6 把每个游戏放在独立虚拟显示屏（display 0=桌面、2=FGO、3=MementoMori），而驱动固定使用 `nemu_ipc` display 0，截图与触控都只作用于桌面，识别器因此恒为 `Unknown`。
  - 连接 `mumu12://N` 时用 `dumpsys activity activities` 找出前台包名匹配的 display（FGO：`fatego`/`fategrandorder`；MementoMori：`mementomori`），再由 `dumpsys display` 查出逻辑屏号对应的物理屏号（两者编号不同，禁止按编号猜），之后截图走 `screencap -d <物理屏>`、点击/滑动走 `input -d <逻辑屏>`、长按拖拽走 `input -d motionevent`。
  - 游戏在主窗口（display 0）时行为不变，仍走 `nemu_ipc`。`transport` 字段会显示 `mumu12_adb_display2 (FGO on com.bilibili.fatego)`，重定向失败则附原因并回退 display 0。
  - 环境变量 `EPHEMERIS_MUMU_DISPLAY`：`off`/`0` 关闭自动检测，正整数强制指定 Android display id。
  - `mm` 子命令改用 MementoMori 提示，其余任务默认 FGO。
- **ADB `screencap` 多显示屏警告污染 PNG**：未指定 `-d` 时 `exec-out screencap -p` 会先输出 `[Warning] Multiple displays…`，导致 `Invalid PNG signature`；解码前剥离 PNG 签名之前的文本。

### Known limits
- 仅 `mumu12://` 驱动做了虚拟屏重定向；`adb://` 与 nemu 不可用时的 ADB 回退仍只抓 display 0（仅修了警告污染）。
- 同一包名出现在多个 display 时取编号最小者（本机 MementoMori 在 display 3 与 5 各有一个实例）。
- 本机无 MSVC，未做本地编译；以 CI 与实机验收为准。

## [v1.0.0-rc.36] - 2026-12-18

新增跨模拟器通用宿主机代理引擎，解决 MuMu 12 / 雷电 9 / BlueStacks / 夜神 / 逍遥 / AVD / 真机登录 MementoMori 等海外服游戏的连网与代理配置问题。

### Added
- **多模拟器通用代理引擎（`ephemerisd::toolkit` / `core-ipc` / `ephemeris-cli` / Flutter 工具集）**：
  - **宿主机代理自动侦测**：自动读取 Windows 系统代理注册表（`ProxyEnable`/`ProxyServer`）、环境变量（`HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`）并快速探测 Clash/Mihomo/v2rayN/Sing-box/Shadowsocks 常用本地监听端口（7897/7890/10809/10808/2080/1080 等），支持一键点选。
  - **多模拟器型号与网络拓扑自动识别**：自动区分 MuMu 12、雷电 9、BlueStacks、夜神 Nox、逍遥 MEmu、Genymotion、AVD 与实体手机，自动读取 `ip route` 默认网关与 `adb reverse --list` 活跃隧道。
  - **默认 `adb_reverse` 通用反向隧道模式**：自动执行 `adb reverse tcp:<port> tcp:<port>` 并完整写入 Android 全局代理三项设置（`http_proxy` / `global_http_proxy_host` / `global_http_proxy_port`），**全模拟器 + USB 真机通用、宿主机代理无需开启 Allow LAN、穿透 Windows 防火墙**；保留 `gateway_lan` 直连模式并自动替换非法回环 IP；清除时一并移除所有代理字段与 ADB 隧道。
  - **多开一键批量应用与实时连通性自检（`toolkit.test_proxy`）**：支持一键将代理同步至全部在线模拟器/设备（`apply_to_all` / `--all`），提供宿主机监听 + 模拟器内 TCP 连通性自检，并内置针对 **MementoMori（Unity/gRPC）** 的宿主机 TUN 模式与本地转发说明。

## [v1.0.0-rc.35] - 2026-12-18

全功能与 V2 扩展特性开发闭环完成，正式进入统一实机测试阶段。

### Added
- **`T5-01` (`FEAT-V2-01`) `plugins/fgo-present-box` & `plugins/fgo-fp-gacha`**：
  - `fgo-present-box`：礼物箱条件筛选领取插件，内置圣晶石/呼符硬保护、种火单条堆叠上限、临期优先与现行所持剩余空位 Fail-Closed 门禁，默认 `dry_run = true`。
  - `fgo-fp-gacha`：友情池连续 10 连 + 满仓自动交接 `fgo-card-enhancer`（搓丸子）/ `fgo-card-seller`（低星变还）清理流水线，物理锁定友情池并永久保护友情稀有从者。
- **`T5-02` (`FEAT-V2-02`) `plugins/fgo-lottery-farmer`**：
  - 无限池自动抽箱引擎（前 10 箱大奖提前重置 / 第 11 箱起抽空百连重置 + 礼物箱 400 上限水位守卫与自动交接）。
  - 声明式 3T 周回战斗辅助引擎（Wave 技能/御主换人/宝具序列校验、严禁圣晶石回体硬护栏、苹果种类与配额上限控制、翻车 Fail-Closed 停机）。
- **`FEAT-V2-04` 便携配置与脚本快照备份/恢复（`ephemerisd::backup` / `config.{export,import}_bundle` / `ephemeris-cli bundle`）**：支持导出账号配置、保留策略、Cron 计划、自定义脚本与 MementoMori 校准锚点至带 SHA-256 校验的 `ephemeris.bundle.v1` JSON，默认脱敏凭证，导入前强制执行全量脚本安全静态校验与 Dry-Run 预检。
- **锁定态比对扩展从者页签（`ephemerisd::lock_audit` / `windows-client`）**：支持 `asset_category = "servant"`，自动识别并跳过 `exp:*`/`fou:*` 强化素材卡（`shop_skipped_materials`），严格对齐账本从者口径。
- **全链路贯通（`core-engine::script` / `ephemerisd` / `ephemeris-cli` / Flutter Desktop）**：任务脚本引擎新增 `present_box_claim`、`fp_gacha_pipeline`、`lottery_open`、`battle_loop` 步骤原语与 2 套官方内置 V2 脚本模板；Cron 调度支持 `mm-daily-routine` 持久化配置与全部 FGO V2 插件；Flutter「插件配置」页新增 6 插件动态配置表单、V2 Dry-Run 演练台与配置备份恢复入口。

## [v1.0.0-rc.34] - 2026-12-17

### Added
- **MementoMori 实机 10 帧标定（`game-mementomori` / `mm-daily-routine`）**：基于 10 张 MuMu 12 国际服繁中 `1920x1080` 实机截图标定全部 8 页签底栏、大厅/弹窗/子页锚点与 4 个付费/抽卡禁止区，`inspect_mm_frame` 10/10 精确分类。
- **FGO 桌面端「锁定态比对」页签 & `auto_lock` 外侧挂锁探针升级**。

## [Unreleased] - 2026-12-16

### Added
- **卡框存在性物理护栏（`core-vision` / `ephemerisd`）**：新增 `check_card_frame_presence`（基于内部梯度能量、强边密度、动态范围与外框对比度）与 `detect_unified_lock_mode_active`，在特征检索前拦截空背景/渐变光晕/空列表提示面板，从根源阻断空槽位绕过余弦相似度误认具体卡牌。
- **`FEAT-FGO-15` 双仓重复数量统计与对账导出（`core-ledger` / `core-ipc` / `ephemerisd` / `ephemeris-cli` / `windows-client`）**：按 `asset_id` 汇总现行所持 + 灵基保管室的持有数、锁定数、未锁数、需保留数（可配水位）、可加锁候选、可售出候选及「持有 `< 保留水位` 且 0 锁定」异常标记，提供 `ledger.duplicate_stats` RPC、UTF-8 BOM CSV/JSON 导出、`ephemeris-cli duplicates` 与桌面端「重复统计 & 加锁」视图。
- **`FEAT-FGO-16` 按需安全加锁引擎（`ephemerisd::auto_lock` / `ephemeris-cli auto-lock` / `windows-client`）**：在验证左侧栏进入「统一锁定」模式后执行只加锁绝不解锁操作；强制 5 层 Fail-Closed 护栏（卡框存在性 + `lock_score < 0.35` 只锁不解 + `0.995 / 0.015` 写门禁 + 单卡配额扣减 + 默认 Dry-Run 与前后截图/SQLite 审计留证）。
- **`FEAT-CORE-07` 声明式自动化任务脚本引擎与内置编辑器（`docs/specs/automation-script-spec.md` / `core-engine::script` / `ephemerisd::script_runner` / `ephemeris-cli script` / `windows-client`）**：引入 `ephemeris.script.v1` 声明式步骤规范、静态安全护栏校验、`~/.ephemeris/scripts/` 持久化与 3 套内置 FGO 国服模板，并在 Flutter 桌面端新增「任务脚本」可视化步骤 + JSON 双向编辑器（含护栏校验、导入导出、Dry-Run 预览与二次确认执行）。
- **`FEAT-CORE-03` 多账号档案隔离与切换（`core-ledger` / `ephemerisd` / `ephemeris-cli` / `windows-client`）**：新增 `account.{list,upsert,delete}` RPC、`ephemeris-cli account` 与桌面端顶部栏多账号切换及档案管理弹窗，全链路按 `activeAccountId` 隔离账本、策略、待办与审计日志。
- **`FEAT-CORE-04` 后台 Cron 真实定时调度器（`ephemerisd` / `windows-client`）**：在 `EphemerisDaemon::run` 中启动 30 秒后台定时调度循环，支持绑定 `fgo-inventory-scanner`、`fgo-maintenance-planner` 与任意 `script:<id>` 任务脚本；新增 `cron.{delete,trigger_now}` RPC 与桌面端立即执行/删除操作。
- **`FEAT-CORE-05` 桌面 Toast 与 Webhook 告警中心（`ephemerisd::notify` / `ephemeris-cli` / `windows-client`）**：新增 `~/.ephemeris/notify_config.json` 持久化、`notify.{get_config,save_config,test}` RPC 与 `ephemeris-cli notify-test`，自动对接急停熔断、高阶待办入队与定时巡检结束告警，支持 Bark / 飞书 / 企业微信 / Telegram。
- **`FEAT-FGO-04..14` 低/高阶维护计划实装（`ephemerisd::fgo_planner` / `ephemeris-cli plan` / `windows-client`）**：将 `fgo-card-enhancer` 与 `fgo-card-seller` 接入实机 SQLite 账本与 `fgo.plan_maintenance` RPC，强制 `FEAT-SAFE-03` 24h 双仓新鲜度门禁与 5★ 礼装白名单合并，自动去重入队二级待办并在「高阶审阅」页支持一键核算与签发 `QuotaToken`。
- **`FEAT-UI-04` / `FEAT-PLUG-01` 插件策略持久化与 `FEAT-FGO-02` 盘点中段看门狗**：新增 `plugin.{get_config,save_config}` 持久化、桌面端 `.epkg` 插件安装与特征包同步入口；在 `scan_inventory_with_driver` 中新增连续 2 帧确认的盘点中途弹窗中断 fail-closed 守卫。

## [v1.0.0-rc.32] - 2026-12-17

修复 `lock-audit` 在指令纹章页把 1 张卡读成「未识别」的问题（只读审计识别，不改门限）。

### Fixed
- **审计识别缺少仓库盘点的微位移重试**：纹章页第 2 行第 1 列的「纹章：死尸」`cc:8400030` 首次裁剪得 `r1=0.9195 / r2=0.8264`（次位为「纹章：光轮」`cc:8400050`），`margin=0.093`，不满足分类内门限（`r1≥0.900 且 margin≥0.130`），被记为未识别；同一张卡在仓库盘点里能识别（置信度 0.997、余量 0.183），因为盘点在首次判未知后还有一轮微位移重试（12 个偏移）。纹章画面较小，相似度对 2–3px 的裁剪偏移很敏感：实测偏移 `(+3,0)` 时 `r1=0.9336 / margin=0.162`，用同一组门限即可通过。
- `ephemerisd::live_runner` 的微位移偏移表抽为共享常量 `MICRO_SHIFT_RETRY_OFFSETS`；`ephemerisd::lock_audit::identify` 复用同一张表与同一门限（`r1 ≥ 0.995`、`margin ≥ 0.015` 以及分类内门限不变），仅当首次裁剪未通过时才尝试偏移裁剪。
- 新增单测：偏移表大小/范围/无重复；门限判定边界。

### Verified (live, 2026-12-17)
- 离线复刻 `identify()`：纹章页 7 张未锁卡中 6 张首次裁剪命中，`cc:8400030` 在偏移 `(+3,0)` 命中；3 个空槽仍全部判空。
- 实机复测（CI 产物，独立端点 + 账本拷贝，只读）：指令纹章页面未锁 7 = 账本 7、未识别 0、`matches=true`；概念礼装回归 255 = 255、未识别 0、`matches=true`。

## [v1.0.0-rc.31] - 2026-12-17

撤回 rc.30 的「按页签几何」，恢复单一几何；保留 rc.30 的其余修复。

### Fixed
- **撤回错误的纹章几何**：rc.30 把纹章页的卡顶当成 y=239、卡高 198，导致裁切框整体偏 45px，挂锁条落空，整页 247 张全部读成「未知」。实测纹章与礼装网格相同（卡顶 284、行距 300，挂锁在卡顶下约 +135）；239 是列表容器固定的上沿（连续下拖和等待后都不变）。纹章卡画面较矮（约 185px），但与礼装占同样的格子，裁切仍用 268 高，与仓库盘点的取图方式一致。
- 删除 `ReturnShopGeometry` 的页签区分，只保留一个常量 `RETURN_SHOP_GEOMETRY`。

### Verified (live, 2026-12-17)
- 指令纹章（rc.29，几何与本版相同）：页面未锁 7 张、账本未锁 7 张，总数一致；6 张识别并与账本一致，1 张页面卡未通过识别门槛（账本侧为 `cc:8400030`），故结论标为不确定而非「一致」。
- rc.30 的纹章结果（247 张全未知）是几何错误所致，作废。

## [v1.0.0-rc.30] - 2026-12-17

修复 rc.29 `lock-audit` 在指令纹章页签上的复测问题。

### Fixed
- ~~**纹章页卡片几何错误**~~（**结论错误，已在 rc.31 撤回**：纹章页与礼装页网格起点相同，卡顶 y=284、行距 300；当时量到的 y=239 是列表容器固定的上沿，不是卡顶。）
- **「到页首」判定过松**：滑块 1 像素约等于 70px 列表位移，只看滑块位置会把「差几行才到顶」当成页首（纹章页滑块在页首时中心约 297，旧阈值 300 过紧、放宽后又过松）。改为：滑块在顶部附近后再向下拖一次，帧确实不动才算页首；回页首最多拖 80 次（旧版 12 次，从列表末尾回顶不够）。
- **到底时丢掉最后一小段**：旧版把「位移 < 60px」直接当到底并丢弃这一帧；现在任何 ≥ 8px 的位移都并入，下一次拖不动且滑块在末端才算到底。
- **位移校正的行集合不一致**：校正位移时候选值不同会选出不同的行集合，能量不可比；改为固定行集合。
- 列表区域上沿从 258 调到 238（纹章第一行卡顶 239）。

## [v1.0.0-rc.29] - 2026-12-17

修复 rc.28 `lock-audit` 在实机上暴露的三个缺陷。

### Fixed
- **停止条件**：旧版要求「最早出现带锁卡的那一行」整行带锁才停；未锁/已锁的分界通常落在一行中间，这时永远停不下来，会一路扫到列表尽头。改为出现任意一个整行带锁的行即停。
- **空槽被当成未锁卡**：列表最后一行通常不满，空槽既无挂锁也识别不出，旧版把它计成「未识别的未锁卡」，还会让排序检查误报。现在空槽单独判定并不计入。
- **拖动没动被当成列表到底**：首次运行在页首拖动一次未生效，被直接当成到底，给出看似正常但错误的结论。现在只有滚动条滑块确实在末端才算到底；中途拖不动会重试，连续 3 次仍不动就报错中止。
- 新增单测：分界落在行中间、不满一行。

### Verified (live, 2026-12-17, rc.28 CI build)
- 概念礼装：页面未锁 255 张，与 rc.26 账本逐 `asset_id` 完全一致（差异 0、未识别 0、排序一致、走到锁定区，37 步 70 秒）。这是游戏自身给出的独立真值，证实 rc.26 的锁定判定修复对礼装正确。
- 指令纹章页签：因上述缺陷结果不可信，待 rc.29 重测。

## [v1.0.0-rc.28] - 2026-12-17

新增「锁定态自动比对」：用游戏内「灵基变还」页核对账本的锁定标记（只读）。

### Added
- **锁定态比对 `inventory.lock_audit` / `ephemeris-cli lock-audit`（`core-vision/src/return_shop.rs` / `ephemerisd/src/lock_audit.rs`）**：模拟器需事先停在「灵基变还」页的目标页签上。命令把列表拖回页首，逐张判断卡片左缘外侧是否有挂锁，识别其中**未锁**的卡片，读到第一整行带锁卡为止；再按 `asset_id` 与账本最新一次完成快照的未锁卡逐项对数。
  - 输出每个有出入的 `asset_id`（页面未锁数、账本未锁数、差值），差值为负表示账本把可出售的卡记成了已锁。
  - 支持 `craft_essence`（礼装）和 `command_code`（纹章）两类。
  - 新增页面专用的 5 列卡片落位、相邻帧纵向位移测量（全范围搜索，用于确定列表的绝对位置和判断是否到底）、当前页签识别与挂锁检测；均有单测。

### Safety
- **只拖动，不点卡**：该页点卡片等于选择出售、`决定` 即售出。比对全程只对卡片列之间的空隙做纵向拖动，不点任何卡片、`决定`、`统一锁定`、`统一标记`；不写账本。
- 每一帧都确认仍在「灵基变还」页且页签正确，否则立即中止；拖动后两帧无法对齐（列表还在动）也中止。
- 识别沿用仓库盘点的置信度门槛，未放宽；未通过识别的未锁卡单独计数，并使结论标为不确定。

### Notes
- 实机取证（2026-12-17）：该页把未锁卡排在最前；整页 846 张礼装中带锁 591 / 未锁 255，与 rc.26 账本快照的总数一致。该页页头标称 841，与实数差 5，原因待查。
- 本次只提供 RPC 与 CLI，桌面客户端尚未接入展示。客户端里该按钮的交互与结果呈现留待下一步。

## [v1.0.0-rc.27] - 2026-12-16

安全加固：新增「灵基变还」售出页识别，盘点与自动加锁在该页一律 fail-closed。

### Fixed
- **`灵基变还` 被误判为仓库（`core-vision/src/roi.rs`）**：该页与灵基一览共用页签栏和卡片网格，旧版把它判成 `灵基一览 · 礼装`，并按 6 列切格（实为 5 列、右侧有奖励面板）。该页点卡片是「选择出售」、`决定` 即售出，若在此页执行盘点滑动或 `auto_lock` 的点卡，存在误选卡片的风险。
  - 新增 `FgoUiScreenState::ReturnShop`，用右侧深红色 `清除全部选择` 按钮 + 下方深色奖励框 + 左侧暖色 `选择对象` 三个独立探针判定；3 张实机帧命中（0.53 / 0.77 / 0.52），其余 443 张已采集画面 0 误报。
  - 盘点（含单页模式）检测到该页直接报错中止，不切格、不滑动、不写账本；盘点中途出现按「中途打断」fail-closed 中止；`auto_lock` 同样中止；自动导航在该页只会点左上角「关闭」。
  - 新增单测覆盖正例、缺任一探针的反例以及与 `Inventory` 的优先级。

### Notes
- 这是「用灵基变还页做锁定态自动比对」的第一步（先保证安全）。逐卡比对本身尚未实现：设计与取证记录见 `TODO.md` 与 `feature.md`。
- 未改动 `FEAT-SAFE-02` 阈值及任何匹配阈值。

## [v1.0.0-rc.26] - 2026-12-16

修复 rc.25 实机反馈的「未锁定卡牌也被标记为锁定」：盘点的锁定判定改为只看卡框左缘外侧的真实挂锁图标。

### Fixed
- **锁定误判（`ephemerisd/src/live_runner.rs`）**：旧逻辑 `roi.is_locked || 卡框内左缘探针 || force_locked`。卡框内探针统计 `x∈[card.x-9%..card.x+7%]` 的纯白像素（≥5.5%），会把 ≤3★ 卡银白色的左边框当成挂锁；左上角 ROI 又会被浅色卡面误触发。结果是所有 ≤3★ 礼装 / 指令纹章整类被记为已锁（rc.25 账本：3★ 礼装 218/218、3★ 纹章 114/114 全锁，实际大量未锁）。
  - 新增 `detect_card_padlock`：只采样卡框**外侧**条带 `x∈[card.x-7.5%w..card.x-1.2%w]、y∈[card.y+38%..card.y+64%]`（挂锁横跨卡框左缘，外侧只有深蓝 UI 底），亮像素（luma>165）占比 ≥0.20 判为已锁。
  - 盘点路径的 `is_locked` 改为 `padlock_detected || force_locked`（未识别格仍保守记为锁）。
  - 离线回归（rc.25 实机 20 张盘点帧 / 194 格）：旧逻辑判锁 149、新逻辑 113；36 个差异格全部人工目视确认为未锁（35 个礼装 + 1 个空提示面板误格），其中 36/36 由卡框内探针造成、8 个同时被左上角 ROI 触发；反向（旧未锁/新锁）0 个；无挂锁格占比 0.000，有挂锁格 0.38–0.46，阈值 0.20 落在空档中央。
  - 新增单测 `card_padlock_detection_ignores_silver_frames_and_bright_artwork`。

### Notes
- **写入侧护栏未改**：`auto_lock`（加锁）仍沿用「`roi.is_locked`/`lock_score`/卡框内探针任一命中即跳过」的保守判定（只加锁绝不解锁，`FEAT-SAFE-01`）；这意味着银框低星卡暂时不会成为自动加锁目标，待实机验证后再放宽。
- 账本里已有的 rc.25 及更早快照的锁定数据含误判，请用 rc.26 重新盘点。
- 未改动 `FEAT-SAFE-02`（0.995 / 0.015）及任何匹配阈值。

## [v1.0.0-rc.25] - 2026-12-16

修复 rc.24 实机复验中「从主界面发起盘点在公告页面循环 3 次后停止」：主界面被误判为 `SubPageWithBackButton`，导航反复点「通知」→ 关公告 → 再点「通知」。

### Fixed
- **主界面识别（`core-vision/src/roi.rs`）**：`has_bottom_right_menu` 原先还要求右下「菜单」胶囊下方 `(1780,1028)` 亮度 < 175；实机主界面该处是明亮背景/横幅（实测 177.2），导致主界面永远进不了 `HubWithMenuButton`，转而命中与「关闭/返回」几何相同的左上「通知」胶囊，被当成子界面。现在只保留三个胶囊亮色探针，并新增「胶囊内有深色标签文字」判定（区域 `x 1700..1861, y 945..1006` 内 luma<110 像素 ≥ 400；实机主界面/编制菜单 1958，公告白页 0）。
- **底部菜单展开检测（`core-vision/src/roi.rs`）**：`MenuDockOpen` 原先嵌在 `has_bottom_right_menu` 分支内，但菜单展开后右下胶囊变成「关闭」并上移，三个探针全部失效，dock 永远无法识别（实机 dock 帧被判成子界面）。现改为独立检测 `y 770..930` 的白色菱格列投影（≥5 个 150–300px 白块且含 `x≈457` 的「编队」块），返回 `formation_x` 与 `formation_y=894`（实机点 (457,894) 可进入编制菜单）。
- **单测**：`classifies_fgo_ui_screen_states` 的 `HubWithMenuButton` / `MenuDockOpen` 段按实机几何重写（含空白胶囊、<5 块的反正例）。

### 备注
- 离线回归：177 张历史/实时帧（`_nav_dbg`、`live_preview`、`audit_snapshots`、`filter_debug`、`_cc_pages`）中，hub 判定翻转的恰好是 27 张实机主界面帧，dock 仅命中 1 张实机 dock 帧，无误报。
- 未改动 `FEAT-SAFE-02` 及任何匹配门槛。

## [v1.0.0-rc.24] - 2026-12-16

修复 rc.23 实测中指令纹章 13 个未识别（16/1718 中占 13 个）。离线用 `ephemeris-cli inspect` 对 60 张 adb 截图逐格复现，成因分两类。

### Fixed
- **指令纹章特征库按透明通道处理（`tools/fgo-cn-asset-builder/src/pack.rs`）**：Atlas 的指令纹章 PNG 为 128x128 RGBA，25%–58% 的像素完全透明且 RGB≈黑色；旧特征库忽略透明通道，把透明区当黑色，而游戏内这些位置显示蓝灰色卡底（实测均值 RGB 83/113/138）。勋章型纹章（如「利维坦」「高跟鞋公主」「白色器物的令印」）与自身实卡的相似度只有 0.73–0.86，被判未知。现在构建特征库时把指令纹章先合成到该卡底色上再取特征（仅指令纹章；不透明图标不受影响）。离线验证：50 页 540 个格子，原已命中的 517 格零变化，原未知的 23 格中 22 格在**未改动的原有判定门槛**下命中（相似度 0.91–0.98），剩 1 格（纹章：死尸，与「纹章：人类」相似，余量 0.118 < 0.13）保持未知。
- **末页空格不再计入（`ephemerisd/src/live_runner.rs`）**：末行只有 1 张卡时，其余 5 格是纯背景，原空格判定要求三通道标准差 < 20，实测空格为 20.5–34.9 导致漏判；放宽到 < 40（真实卡片实测 ≥ 43.8），其余条件（无亮像素、偏蓝、相似度 < 0.78）不变。纹章总数预期由 250 行回到与游戏页签一致的 247。

### 备注
- 未改动 `FEAT-SAFE-02` 及任何匹配门槛。
- 新特征库随 Windows 发布流水线自动重建并打入发行包；旧包的 `.ephpack` 不受影响。

## [v1.0.0-rc.23] - 2026-12-15

修复 rc.22 实测中筛选后列表为空时写入垃圾记录：保管室没有从者，游戏显示「没有符合设定条件的对象。」，扫描把空背景切成 7x3 网格并写入 36 条记录。

### Fixed
- **空列表识别**：新增 `is_empty_list_notice`，扫描首帧检测到该提示框时本阶段按 0 件记录，不切格、不识别。

## [v1.0.0-rc.22] - 2026-12-15

修复 rc.21 实测中灵基保管室筛选失败：弹窗可能停在列表顶部，拖动滚动条滑块只会落到两端而跨过「种类」行。

### Fixed
- **筛选滚动**：改为在弹窗内容区逐步拖动并每轮重新定位「种类」行（最多 12 轮，到端反向一次），不再依赖滚动条滑块位置换算。
- **筛选 fail-closed**：勾选「筛选」后若弹窗打不开、找不到「种类」行、按钮无法识别或勾选校验不符，点击「取消」并中止本阶段，不再在未筛选的状态下继续扫描。

## [v1.0.0-rc.21] - 2026-12-15（基于 rc.20 实机日志与筛选弹窗真实截图：连发公告循环关闭、筛选「种类」行精准定位与按 thumb 回中）

### 实机问题修复（依据 `~/.ephemeris/logs`、`filter_debug` 取证截图及 adb 只读复现）
- **修复从「老位置」启动时「关闭弹层 ↔ 返回上级」来回乒乓导致导航中止（`ephemerisd/src/live_runner.rs`）**：
  - 实测公告为连发多张，每点一次右上 `X` 才露出下一张；rc.20 的关闭预算仅 3 次且中间插入左上「返回」点击，差一步即超限；
  - 关闭预算提升到 8 次连续计数、关闭期间不再点击返回；导航步数上限 `20 → 24`。
- **修复筛选弹窗「种类」行被误滚出视野、误认其它三按钮行（`core-vision/src/roi.rs` / `ephemerisd/src/live_runner.rs`）**：
  - 实测弹窗打开时「种类」行本就可见（`thumb ≈ 346`，`y ≈ 320..400`），rc.20 仍无条件把滚动条拖到 `y=392` 把它推出视野；现改为**先检测，已就绪则不滚动**；
  - 实测滚动条 thumb 映射：`156` = 列表顶（稀有度/职阶），`≈346` = 种类可见，`≈446` = 效果复选框区；未就绪时按 thumb 目标 `340` 并按 `0.83` 的实测衰减系数补偿拖动，最多 4 轮；
  - `find_filter_kind_row_y` 新增判别：真正的「种类」行下方紧跟「效果类型筛选适用对象」的**双按钮行**（`宝具 / 持有技能`），其余三按钮行（宝具类型、属性等）均无此特征，6 帧实测零误判；补充合成帧单测。
- 删除已失效的 `PT_FILTER_SCROLL_START/END` 常量。

## [v1.0.0-rc.20] - 2026-12-15（修复「游戏公告」等全屏弹层上发起盘点时盲扫盲滑并写入垃圾账本、导航未到达时 fail-closed 中止、筛选种类行确定性重试与取证）

### 实机问题修复（基于 `v1.0.0-rc.19` 本机实测日志 + 截图）
- **修复从「游戏公告」等全屏弹层发起盘点时无法自动导航（`core-vision/src/roi.rs` / `ephemerisd/src/live_runner.rs`）**：
  - 新增 `FgoUiScreenState::ModalWithTopRightClose` 状态，按右上角 `X` 关闭框的实测像素特征（公告页两角 `≈(12,38,51)` 深蓝黑框 + 框内 `≥ 220` 个白色像素；仓库/编制页同位置 `> 145`，互不误判）识别；
  - 自动导航遇到该状态时点击右上角关闭 `(1858, 52)`（最多 3 次），随后沿既有「返回 → 主界面 → 菜单 → 编队 → 灵基一览」路径继续；导航步数上限 `12 → 20`，`Unknown` 画面先等待并复核最多 3 次（避免把场景过渡帧误判为未到达）。
- **修复导航放弃后仍在陌生界面盲扫盲滑并写入垃圾账本（`ephemerisd/src/live_runner.rs`）**：
  - 实测 `rc.19` 在「游戏公告」页：导航 `Unknown` 后继续把公告页识别成 `7x2` 网格、连续翻页并向账本写入 `matched=0 unknown=26/45/45` 共 116 条 `__unknown__` 记录；
  - 导航改为返回 `NavOutcome { Ready, ReadyEmpty, NotReached }`；`NotReached`（`Unknown` / 返回超限 / 黑屏超时 / 步数用尽）时盘点直接报错中止——**不分割、不滑动、不写账本**，会话进入 `FAILED` 并提示手动进入灵基一览后重试。
- **筛选「种类」行定位失败不再一次放弃（`ephemerisd/src/live_runner.rs`）**：
  - 首次采样未命中白/蓝按钮时，在调用 AI 兜底之前先做最多 3 轮确定性重试（交替向下 300px / 向上 300px / 向下 140px 滚动弹窗），每轮重新定位种类行，重试期间不再回退到固定 `y=674`；
  - 每次失败自动保存弹窗截图与探针数值到 `~/.ephemeris/filter_debug/`（保留最近 12 组，按修改时间清理），为后续坐标校准提供实机证据。

### 已知限制
- 本版筛选逻辑只做了「重试 + 取证」，**未对筛选弹窗坐标做实机校准**（本地无弹窗样本截图）；若重试后仍失败，请把 `~/.ephemeris/filter_debug/` 下的文件提供出来。
- 识别率 5% 失败的归类分析尚未完成，本版不含相关改动。

---

## [v1.0.0-rc.9] - 2026-12-14（修复 MuMu V6 `nemu_input_event_touch_up failed: 2`、修复常规金底卡翻页相位偏移、新增实时画面定期自动刷新与扫描逐页实时推流）

### 实机修复与体验升级
- **修复 MuMu V6.8.21 翻页触发 `nemu_input_event_touch_up failed: 2`（`core-hal/src/mumu12.rs`）**：
  - 优先尝试加载 MuMu 12 v4.1+/V5/V6 多指接口 `nemu_input_event_finger_touch_down` / `nemu_input_event_finger_touch_up`；
  - 保留 `nemu_capture_display` 超低延迟零拷贝抓帧（~40ms），当 `nemu_ipc` 触控注入返回非零错误码时自动平滑降级并切换至 MuMu 实例本地 ADB 端口（`127.0.0.1:<adb_port>` / `emulator-5554`）执行 `input swipe / tap`，彻底消除翻页报错中断。
- **修复常规金底「从者」卡翻页后红框偏高 26px 导致 `__unknown__`（`core-vision/src/grid.rs`）**：
  - 针对普通金卡底栏（平滑金色横条 `row_gx` 偏低但 `proj_y` 偏高），升级 `detect_row_spans` 同时最小化行间空白带内的 `row_gx + 0.85 * proj_y` 并对齐上下 12..16px 卡框边缘，同时将 `FGO_GRID_VIEWPORT` 高度扩展至 `792px`（`y=277..1069`），确保翻页后的第二行卡面也不被底缘截断。
- **实时画面定期自动刷新 + 扫描期间逐页实时推流（`ephemerisd` / `windows-client`）**：
  - `ephemerisd` 在每扫完一页时立即广播 `event.preview_updated` 通知，桌面端实时刷新当前页画面与 ROI 识别框；
  - 桌面端监控台新增 **「定时刷新画面」** 开关与周期选择（默认开启 `3秒`，支持 `2秒 / 3秒 / 5秒 / 10秒 / 关闭`），改用内存纹理 `Image.memory` + `gaplessPlayback` 无闪烁渲染，避免 Windows 文件锁与缓存滞留。

---

## [v1.0.0-rc.8] - 2026-12-14（修复 Dry-Run 100% 后会话未自动结束、修复翻页后网格垂直偏移导致 `__unknown__` 误拒与提前停扫）

### 实机问题修复
- **修复 Dry-Run / 自动翻页任务达到 100% 后仍滞留 `RUNNING` 状态（`core-ipc` / `ephemerisd` / `windows-client`）**：
  - `SessionState` 新增 `COMPLETED` 与 `FAILED` 终态；`SessionManager` 新增 `complete_session` / `fail_session`，任务完成或报错时自动切换终态并立即释放设备互斥锁（`mumu12://0`），无需手动点停止；
  - 客户端会话卡片新增绿色已完成 / 红色失败状态提示并自动刷新图鉴与审计日志。
- **修复自动翻页后网格垂直相位漂移导致整页 `__unknown__ FAIL-CLOSED`（`core-vision/src/grid.rs`）**：
  - 修复原 `detect_row_spans` 未按边界命中数归一化（2 命中 vs 3 命中偏置）且锁定到卡内「等级」文字边缘的问题；
  - 改用行间空白带 `row_gx` 谷值 + 邻近卡框水平边 `proj_y` 峰值归一化相位检测，并将最大行裁剪容差收紧至 `6%`，实测在 `0..299px` 任意翻页垂直偏移下卡框定位误差 `≤ 1px`。
- **修复翻页去重误判与单次步距过大问题（`core-vision/src/scroll.rs` / `ephemerisd/src/live_runner.rs`）**：
  - `ScrollDeduplicator` 禁止 `__unknown__` 与 `__unknown__` 互相匹配，防止未知行触发假去重与提前停扫；
  - 将无惯性滑动步距校准为 `290px`（约 `0.97` 行，`y: 760 → 470` + `150ms` 末端驻留），保证相邻两页稳定保留 ≥1 行完整重叠不漏卡；
  - 新增像素级到底检测（连续两次滑动视口无变化自动判定触底），并将默认 `max_pages` 提升至 `150` 页以覆盖 600+ 从者 / 800+ 礼装完整仓库。

---

## [v1.0.0-rc.7] - 2026-12-14（客户端退出关联进程提醒与一并终止、桌面端内置「进程管理」控制台）

### 新增功能
- **退出客户端智能提醒与关联进程联停（`apps/windows-client/lib/main.dart`）**：
  - 接入 `AppLifecycleListener.onExitRequested` 拦截 Windows 原生关闭按钮（`X` / `Alt+F4`）以及顶部退出按钮；
  - 退出前自动刷新并列出当前仍在运行的关联后台进程（`ephemerisd`、`ephemeris-cli stdio-bridge`、`adb.exe` 及 Windows 残留旧守护进程）与活跃会话提示；
  - 支持用户按需勾选是否同时终止 `ephemerisd` 与 `adb kill-server`，或一键选择 **「仅退出界面（后台继续驻留）」** / **「退出并终止所选进程」**。
- **客户端内置「进程管理」页面（`apps/windows-client/lib/pages/process_manager_page.dart`）**：
  - 实时展示桌面 GUI、IPC 桥接子进程、`ephemerisd` 守护进程、`adb` 调试桥及残留 `ephemerisd.exe` 的 PID、运行时长、路径与在线状态；
  - 支持在客户端内直接对各关联进程执行 **启动 / 重启 / 停止 / 强制终止**，支持对守护进程内任务会话执行 **暂停 / 恢复 / 终止 / 全部急停**，且在 `ephemerisd` 已停止状态下仍可离线探测并重新拉起或管理 `adb`。
- **守护进程与 CLI 进程管理接口（`core-hal` / `core-ipc` / `ephemerisd` / `ephemeris-cli`）**：
  - 新增 `process.list`、`process.stop_all`、`process.adb_start`、`process.adb_kill`、`process.adb_restart` RPC；
  - `daemon.shutdown` 与 `process.stop_all` 关闭前先安全急停所有活跃会话并吊销未用 Quota Token；
  - CLI 新增 `ephemeris-cli process {list, stop-all, adb-start, adb-kill, adb-restart}` 子命令。

---

## [v1.0.0-rc.6] - 2026-12-13（Flutter Desktop GUI 全量接通真实 `ephemerisd`、多页无惯性自动翻页盘点与 CSV/JSON 导出、实机 ROI 精度校准）

### 新增功能
- **Flutter Desktop Windows 控制台全面接通真实 `ephemerisd`（`apps/windows-client` + `ephemeris-cli stdio-bridge`）**：
  - 新增 `ephemeris-cli stdio-bridge` 全双工换行 JSON-RPC 2.0 桥接（复用 OS 级 Windows Named Pipe / UDS，**零开放 TCP 端口、零防火墙弹窗、`< 1ms` RPC 延迟**），实时透传请求/响应与 `event.session_state_changed` / `event.panic_stop` 服务端广播；
  - `ephemeris_windows_client.exe` 启动后自动探测并拉起同目录 `ephemerisd.exe --managed --dev-mode`，支持键盘 `F12` 全局急停与前后台解耦退出（守护进程继续驻留）；
  - **多开监控页**：接入真实 `device.discover` 设备列表、Wi-Fi ADB 无线调试管理弹窗（mDNS 扫描 / 一键连接 / 配对 / USB 一键转 TCP/IP）、一键实机截屏识别（实时展示抓帧图与动态 ROI 识别框 + 明细表）、单页/全自动翻页只读盘点与会话实时进度控制；
  - **资产图鉴页**：接入真实 SQLite + `.ephpack` 3,008 项 FGO 国服图鉴与已扫描所持/保管室计数、仅看已扫描筛选、持久化 5★ 礼装白名单开关、一键导出 JSON / Excel 友好 UTF-8 BOM CSV；
  - **高阶审阅页与审计/定时页**：全面接入真实 SQLite 待审阅队列、滚动审计日志（支持弹窗直接查看保存的调试截图）与持久化 Cron 定时巡检计划。
- **实机多页无惯性自动翻页盘点与持久化导出（`ephemerisd` / `core-ledger` / `ephemeris-cli`）**：
  - `ephemerisd` 默认启用持久化 SQLite WAL 数据目录（`--data-dir`，默认 `<exe_dir>/ephemeris_data`）；
  - 新增 `inventory.scan`、`inventory.export`、`ledger.gallery`、`ledger.update_retention`、`ledger.list_audit_logs`、`cron.list_all` RPC，以及 `ephemeris-cli scan [--scroll] [--out-csv] [--out-json]` 与 `ephemeris-cli export`；
  - 集成 `SwipeOptions`（`150ms` 末端驻留去惯性）+ `is_frame_settled` 静止帧收敛 + `ScrollDeduplicator` 跨页行对齐去重，每一步均监听 `cancel_rx` 确保 `F12` / `panic-stop` 毫秒级急停。

### 实机视觉精度修复（基于 `v1.0.0-rc.5` 真机 `verify-report.json` 反馈）
- **修复浅蓝水/天空背景立绘误触发 `is_selected`（`core-vision/src/roi.rs`）**：收紧右上角选中序号徽章 HSV 饱和度与面积门禁（`h ∈ [205..232], s ≥ 0.72, ratio ≥ 0.24`），消除泳装贞德（`svt:203200`）等浅蓝背景立绘的误报。
- **区分从者与礼装 `is_mlb` 判定并补充卡框坐标/稀有度元数据（`core-ipc` / `ephemerisd`）**：`is_mlb` 仅对概念礼装生效，不再把 5★ 喂杯从者底栏星标误标为礼装满破；同时输出 `asset_category` / `rarity` / `bounds_*` 供 GUI 与报告使用。
- **补充 Atlas CN 英文名从者本地中文化兜底（`fgo-cn-asset-builder` / `ephemerisd`）**：将 `svt:1000200`（`Meltryllis`）等 ASCII 名称规范显示为中文（`梅尔特莉莉丝`）。

---

## [v1.0.0-rc.5] - 2026-12-13（Windows CI `wasmtime 51` 兼容性修复、Flutter Desktop GUI + 特征包全自动打包发布）

### 修复与工程优化
- **升级 `wasmtime 27 → 51`（`Cargo.toml`）**：修复 Rust 1.100 Windows MSVC Runner 下 `wasmtime 27` 触发燃料耗尽 Trap 时的 `STATUS_STACK_BUFFER_OVERRUN (0xc0000409)` 异常；精简特性为 `cranelift + runtime + std` 显著缩短编译耗时。
- **修复 Windows 测试条件编译告警（`crates/ephemerisd/src/server.rs`）**：将 UDS 集成测试模块整体标注 `#[cfg(all(test, unix))]`，消除 Windows CI 下的 `unused_imports` 告警。
- **完善 Windows CI 全量打包（`.github/workflows/ci-windows-build.yml`）**：Windows Runner 自动构建并内置真实 `assets/fgo-cn-latest.ephpack`（含 4,499 枚全破/灵衣特征）、`platform-tools/adb.exe`、`verify-live-fgo.ps1` 与 Flutter Desktop Windows GUI，并自动同步发布至 GitHub Releases 与 Google Drive。

---

## [v1.0.0-rc.4] - 2026-12-11（实机 FGO 国服 12/12 100% 识别校准、全破+灵衣特征索引、GitHub 公开建仓与 Flutter GUI CI 发版）

### 实机视觉校准突破（基于真实 MuMu V6.8.21 FGO 国服灵基一览截图）
- **像素级网格与卡框吸附（`core-vision/src/grid.rs`）**：校准 `FGO_GRID_VIEWPORT` 至 `(110, 277, 1686, 778)`（精准避开左侧栏图标与右侧滚动条），支持真实卡间距的自动边缘吸附与半截行丢弃，实测精准切出 6×2 完整卡片。
- **左缘锁图标 ROI 检测（`ephemerisd/src/live_runner.rs`）**：适配国服真机位于卡框左缘中段的白色锁图标，实机 12/12 锁定卡 100% 命中。
- **零均值通道中心化相关性 + 全破/灵衣特征库（`core-vision/src/features.rs` / `fgo-cn-asset-builder`）**：
  - 统一 `128×128` 头像与 `128×140` 卡框顶部立绘区 1:1 对齐，避字裁剪框 `(26, 34, 80, 56)` 完全避开 `等级116/116` 与底部星级；
  - 对 128 维空间特征做 8 通道零均值中心化（消除正象限直流偏置，Top1–Top2 边距提升 15 倍至 `+0.16..+0.34`）；
  - `fgo-cn-asset-builder` 索引全部 462 名国服从者的 1–4 破及全部灵衣立绘（共 **4,499 枚真实头像特征向量**），`FeatureIndex::search` 按 `asset_id` 聚合最高分；
  - 真实国服截图端到端实测：**12/12（100%）精准识别**（含水迦摩、溶解莉莉丝、杀迦摩、泳装贞德、花嫁尼禄、伊什塔尔、浅上藤乃、妖兰灵衣、艾蕾灵衣、泳装莉莉丝墨镜灵衣、曲亭马琴、尼莫灵衣），单帧视觉总耗时 **39ms**。
- **GitHub 自动化发版与 Flutter GUI 打包**：通过 `gh` 创建公开仓库 `InoriHimea/ephemeris` 并配置 `GDRIVE_RCLONE_CONF` Secret，推送 `v1.0.0-rc.4` 标签触发 Windows Runner 自动编译含 Flutter Desktop GUI 的完整包并同步发布至 GitHub Releases 与 Google Drive。

---

## [v1.0.0-rc.3] - 2026-12-11（实机抓帧闭环、真机视觉网格检验与叠加调试图、真实 FGO 国服特征包、一键验收脚本）

### 新增与修复
- **统一实机驱动接入与真实抓帧（`core-hal`）**：
  - 实现 `AndroidDirectDriver::capture_rgba_frame()`（`adb exec-out screencap -p` 内存直解 PNG，兼容 USB / Wi-Fi 手机）与 `adb shell input tap/swipe` 回退；
  - 新增 `open_live_driver(device_uri)`：对 `mumu12://<idx>` 优先调用 MuMu 12 / V6 `external_renderer_ipc.dll`（同时兼容 `<install_dir>` 与 `<install_dir>\nx_device\12.0`），若 `nemu_ipc` 不可用自动回退至 MuMu 实例 ADB 端口（`127.0.0.1:<adb_port>`）并上报实际通道；
  - 支持 `ldplayer9://<idx>` 与 `mock://<dir>` 统一打开。
- **实时视觉检验、调试叠加图与后台会话执行（`core-ipc` / `ephemerisd` / `ephemeris-cli`）**：
  - `ephemerisd` 的 `session.start` 接入后台异步执行协程（带即时取消令牌，受 `session.stop` / `panic-stop` 瞬时冻结），实际抓帧、跑 `core-vision` 网格切分与 `.ephpack` 匹配，并落盘 Dry-Run 审计图与 SQLite `audit_logs`；
  - 新增 `ephemeris-cli capture --device <uri> --out <png>`（实测抓帧通道、分辨率、视口与耗时）；
  - 新增 `ephemeris-cli inspect --device <uri> [--image <png>] [--pack <.ephpack>] [--out-overlay <debug.png>]`（输出网格切分、卡牌匹配置信度/边距、锁/满破/金星状态，并生成绿/黄/红框视觉叠加调试图）；
  - 新增离线命令 `ephemeris-cli pack-info <.ephpack>`（SHA-256 完整性校验与目录统计）。
- **FGO 国服特征包构建器真实数据源修复（`fgo-cn-asset-builder`）**：
  - 修复原 Atlas Academy CN 404 URL，切换至真实在线接口 `CN/nice_servant.json` + `CN/basic_equip.json`；
  - 修正 4★ 活动赠送从者判定（基于实盘 `coin.summonNum == 0` 准确覆盖全部 52 名活动赠送从者）及友情池稀有从者真实 ID（安哥拉曼纽 `1100100`、Lily `100300`、哈贝特洛特 `404200`、玛丽·安宁 `304900`、织田信胜 `204100`、岸波白野 `2300700`/`2300800`、玛修 `800100`）；
  - 新增 `--fetch-icons` 并发头像拉取，已成功构建含 **3,008 项国服图鉴（462 从者 / 2,506 礼装 / 1,724 硬保护项）与 2,967 枚真实头像特征向量** 的 `fgo-cn-latest.ephpack`（约 772 KB），并随 Windows 包内置。
- **Windows 一键实机验收脚本**：新增 [verify-live-fgo.ps1](tools/verify-live-fgo.ps1)，一键串行执行守护进程检查、特征包校验、设备选择、实机抓帧、视觉切格与叠加图生成、Dry-Run 与急停冒烟。

---

## [v1.0.0-rc.2] - 2026-12-11（内置 ADB、Wi-Fi 无线调试与扫码配对、MuMu V6 / 雷电 9 免 PATH 自动识别、Google Drive CI 分发）

### 新增与优化
- **Android 设备直连全面升级（`core-hal` / `core-ipc` / `ephemerisd` / `ephemeris-cli`）**：
  - 优先直连本机 ADB 服务端口 `127.0.0.1:5037`（`host:devices-l` 协议），免依赖系统 `PATH` 且不重启/冲突第三方工具（如 BBChannel）的 ADB 服务；
  - Windows 发布包与 CI（`.github/workflows/ci-windows-build.yml`）自动内置 Google 官方 `platform-tools/adb.exe` 与 `AdbWinApi.dll` / `AdbWinUsbApi.dll`，实现零配置开箱即用；
  - 新增全套 Wi-Fi 无线 ADB 命令：`ephemeris-cli adb qr-pair`（终端白底黑块二维码 + mDNS 自动配对与连接，0 手输 IP/端口/配对码）、`adb scan`（局域网 mDNS 扫描）、`adb pair`、`adb connect`、`adb disconnect`、`adb tcpip`（自动跳过模拟器精准选实体 USB 手机并自动连 Wi-Fi）；
  - `devices` 支持自动回连已配对的局域网 Android 11+ 无线调试设备，清晰标注 `[USB]` / `[Wi-Fi]` / `[Emulator-ADB]` 及 `unauthorized` / `offline` 状态提示。
- **Windows 模拟器免 PATH 自动发现与 MuMu V6 兼容**：
  - `MuMu12Enumerator` 兼容 MuMu 12 / V5 / V6（`nx_main`、`nx_device\12.0\shell\sdk\external_renderer_ipc.dll`、字符串 `"index"`、UTF-8 BOM 与 `is_android_started`），并支持 Windows 注册表与 C–H 盘常见安装目录自动探测；
  - `LdPlayer9Enumerator` 支持 Windows 注册表与常见安装目录自动探测；
  - 已在 Windows 实机验证 **Android USB/Wi-Fi 手机 + MuMu V6.8.21 设备枚举 + `start --dry-run` + `status` + `panic-stop` 冒烟闭环**。
- **构建产物 Google Drive 自动分发（CI + 本地脚本）**：
  - `.github/workflows/ci-windows-build.yml` 与 `asset-fgo-cn-daily.yml` 集成基于 `rclone` 的可选 Google Drive 自动上传（通过仓库 Secret `GDRIVE_RCLONE_CONF` 启用，未配置自动跳过）；
  - 新增本地一键上传脚本 `tools/upload-gdrive.sh` 并在 `.gitignore` 中忽略 `rclone.conf`。

---

## [v1.0.0-rc.1] - 2026-12-11（全系统 M1–M4 核心代码、安全护栏、Wasm 沙箱、FGO 插件与 Flutter 控制台完工）

### 工程落地摘要（Phase 0 + M1 ~ M4 Core Complete）
- **Phase 0（基建与 CI）**：完成 Rocky Linux 10.3 Rust 工具链部署、核心 `AGPL-3.0` + 插件 SDK `MIT / Apache-2.0` 双协议声明、16 个 Workspace crate 骨架及 3 条 GitHub Actions 流水线（Linux 核心测试/Wasm 校验、Windows x64 自动打包、每日 FGO 国服 `.ephpack` 构建发布）。
- **Milestone 1（守护进程底座、四通道 HAL 与控制台壳层）**：
  - 实现 `ephemeris-plugin-sdk`（`wasm32-unknown-unknown` 零依赖兼容、物理不暴露 `unlock_asset` 等危险接口）；
  - 实现 `core-hal` 异步 `DeviceDriver`/`DeviceEnumerator`、`16:9`/`20:9`/`21:9`/`4:3` 视口自动标定器、`Driver::MockReplay` 离线回放驱动，以及 `Driver::MuMu12`、`Driver::LDPlayer9`、`Driver::AndroidDirect`（ADB + Scrcpy `INJECT_TOUCH_EVENT`）驱动模块；
  - 实现 `core-ipc`（`u32 LE` JSON-RPC 2.0，Windows Named Pipe + Linux UDS `0600`）与 `EPHRGBA1` 三重缓冲 OS 共享内存纹理环（无订阅者零拷贝）；
  - 实现 `ephemerisd` 多开并发 `SessionManager`、`ephemeris-cli`、`core-bridge`（零拷贝纹理描述符 + 自动拉起/分离 + Windows `F12` 全局热键）与 `apps/windows-client` Flutter Desktop 控制台。
- **Milestone 2（国服特征管道、SQLite WAL 账本与共享视觉引擎）**：
  - 实现 `tools/fgo-cn-asset-builder`（Atlas Academy CN 清洗、硬保护标注、JP 未来 12 个月千里眼 EX 交叉比对、`EPHF01` 二进制索引与 `zstd tar` `.ephpack` 打包）及 `ephemerisd` 双通道特征包更新器（支持 HTTP/SOCKS5 代理 + SHA-256 校验）；
  - 实现 `core-ledger` SQLite WAL Schema v1（全部 9 张表）、账号隔离仓储、双仓新鲜度前置锁（缺失/过期配额恒为 `0`）；
  - 实现 `core-vision` 进程级共享推理池、动态 5~8 列 Sobel 网格切分（丢弃裁剪 `>12%` 半截行）、中心 45% 两阶段检索（Fail-Closed `S1 < 0.995` 或 `S1 - S2 < 0.015` 强制 `__unknown__` + `is_locked = true`）、四角与底部 OCR 检测及定距消惯性滚动去重；
  - 实现 `plugins/game-fgo-cn`（简中导航图 + B 服悬浮球/重试/SDK 看门狗）与 `plugins/fgo-inventory-scanner` 纯只读双仓盘点器。
- **Milestone 3（五道安全护栏、Cron/通知与 `.epkg` Wasmtime 沙箱）**：
  - 实现 `pending_high_tier_actions` 生命周期（重扫自动失效旧待办）、15 分钟 TTL `Quota Token` 原子核销/归零拒点/批量撤销、`audit_logs` 500 条滚动清理（同步删磁盘截图）；
  - 实现 `core-engine` **Drag-to-Tap Fallback** 几何安检、**Two-Stage Commit** 确认框 1:1 缩略图独立复核与 `MockReplay` 安全对抗测试套件；
  - 实现 `ephemerisd` 5 位 Cron 定时调度（`Asia/Shanghai`）与 Windows Toast / Bark / 飞书 / 企微 / Telegram Webhook 推送；
  - 实现 `core-plugin-host` 确定性 `.epkg` ZIP 打包、Ed25519 数字签名校验、开发者模式开关与 `wasmtime` 内存/Fuel 沙箱运行时。
- **Milestone 4（FGO 国服初版全业务闭环、Dry-Run 压测与文档）**：
  - 实现 `plugins/fgo-card-enhancer`（防溢出精准喂种火精算 + 普通再临、`1★~3★` 自动升宝、`1★~2★` 自动上锁搓 `Lv.50/55` 小丸子、`3★` 礼装满破分流与高星二级待办）；
  - 实现 `plugins/fgo-card-seller`（一级低星清仓 + 二级 `4★/5★` 溢出规划，自动剔除 0 金方活动赠送从者、千里眼礼装与非白名单 `5★` 礼装）；
  - 通过 4 通道并发（`16:9` / `20:9` / `21:9`）Dry-Run 压力测试，并补齐用户手册（`docs/user-guide.md`）、插件开发指南（`docs/plugin-dev-guide.md`）与社区插件模板（`examples/sample-plugin`）。

---

## [Unreleased / 实机验收与 V2 演进]

- **待本地 Windows 实机验证**：MuMu 12 / 雷电 9 / Android 真机联调验收（`T1-15`）、真实国服截图识别率验收（`T2-15`）及小批量实机压测后正式打标 `v1.0.0`（`T4-08`）。
- **V2 远期扩展**：礼物箱条件领取、友情池连续抽卡流水线、无限池自动抽箱与第二款手游 `.epkg` 插件生态验证。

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
