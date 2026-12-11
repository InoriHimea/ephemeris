# Ephemeris（星历）研发任务规划（TODO & Execution Backlog）

- **对应基线**：`spec-v1.1.0` · 当前工程版本：`v1.0.0-rc.2` · 功能追溯源：[feature.md](feature.md) · **已完成归档（45 项）**：[TODO-m.md](TODO-m.md)
- **当前状态**：Phase 0 及 M1–M4 的全部跨平台 Rust 核心引擎、安全护栏、Wasmtime `.epkg` 沙箱、FGO 国服 4 大官方插件、Flutter Desktop Windows 控制台、CI 流水线及文档均已完成并通过 `MockReplay` 全量单测/对抗测试/并发 Dry-Run 压测（已移入 [TODO-m.md](TODO-m.md)）。
- **以下为仅依赖物理 Windows 宿主机 / 真实游戏账号环境的实机验收门禁，以及 V2 远期扩展待办**：

---

## 待本地 Windows 实机执行的验收门禁（Hardware / Live-Device Gates）

- [ ] **T1-15** `[Windows/CI]` **M1 实机验收**：推仓触发 GitHub Actions Windows Runner 构建产物后，在本地 Windows 机同时连接 MuMu 12、雷电 9 与 Android 手机，实测低延迟 GPU 实时预览（CPU `< 2%`）、`16:9` 宽屏去蓝边标定、关闭 GUI 守护进程不中断及全局 `F12` 急停
- [ ] **T2-15** `[Windows/CI]` **M2 实机精度验收**：采集真实 FGO 国服双仓（现行所持 + 灵基保管室）截图回归集，验证实机只读盘点卡牌 ID 与状态综合识别准确率 `≥ 99.9%`
- [ ] **T4-08** `[Windows/CI]` **M4 实机 Dry-Run 与小批量压测**：Linux 侧 4 通道并发（`16:9` / `20:9` / `21:9`）`MockReplay` Dry-Run 压测已通过（[dry_run_stress.rs](crates/core-engine/tests/dry_run_stress.rs)）；待在本地 Windows 机用真实账号跑通 Dry-Run（停在最终确认框不点确定）与小批量实机联调后正式打上 `v1.0.0` Git Tag

---

## Post-V1 / V2 远期扩展待办（暂不阻塞 V1）

- [ ] **T5-01** `[V2]` FGO 扩展插件：`fgo-present-box`（礼物箱条件领取）与 `fgo-fp-gacha`（友情池连续抽卡 ➔ 满仓自动搓丸子/卖卡流水线） `[FEAT-V2-01]`
- [ ] **T5-02** `[V2]` FGO 扩展插件：无限池自动抽箱与周回战斗辅助 `[FEAT-V2-02]`
- [ ] **T5-03** `[V2]` 接入第二款长线手游底座与日常维护 `.epkg` 插件族（验证多游戏并发日常维护生态闭环） `[FEAT-V2-03]`
