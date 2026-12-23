# Ephemeris（星历）已完成任务归档总索引（TODO-m）

- **归档规范**：本文件仅作为**按年月（`YYYY-MM`）分区的总索引**；每月已完成并验收的研发任务独立归档于 `docs/archive/todo/YYYY-MM.md`，避免单文件无限膨胀。
- **关联入口**：当前活跃待办与统一测试清单 ➔ [TODO.md](TODO.md) · 已完成功能规格归档索引 ➔ [feature-m.md](feature-m.md)
- **最近更新**：`2026-12-23`（当前工程版本：`v1.0.0-rc.58`）

---

## 按年月归档分区目录（`docs/archive/todo/`）

| 年月分区 | 归档文件 | 覆盖里程碑 / 版本范围 | 核心交付摘要 |
| :--- | :--- | :--- | :--- |
| **2026-12** | [docs/archive/todo/2026-12.md](docs/archive/todo/2026-12.md) | `Phase 0`、`M1–M4`、`M4.5 (rc.18–rc.26)`、`锁定态比对 (rc.27–rc.35)`、`M5 (T5-01..T5-04 / rc.33–rc.35)` | 跨平台 Rust 核心引擎与 4 通道 HAL、FGO 国服双仓盘点/强化/卖卡/重复统计/按需加锁/锁定态比对、任务脚本与编辑器、多账号/Cron/告警、`fgo-present-box` / `fgo-fp-gacha` / `fgo-lottery-farmer`、MementoMori 10 帧标定与日常收菜、MuMu 12 一键工具集、便携配置备份恢复（21 个 crate 全量单测/对抗/压测与双 CI 全绿） |

---

## 归档操作约定

1. 每当 [TODO.md](TODO.md) 中某项任务/验收门禁完成后，按**完成日期所在年月**追加写入 `docs/archive/todo/YYYY-MM.md`（跨入新月份时新建分区文件），并从 `TODO.md` 移除，保持 `TODO.md` 仅包含当前活跃待办。
2. 每次新增或更新月度分区时，同步更新上方分区索引表中的「覆盖里程碑 / 版本范围」与「核心交付摘要」。
3. 若该任务对应新功能规格的正式落地，同步按同一 `YYYY-MM` 分区归档至 `docs/archive/feature/YYYY-MM.md` 并更新 [feature-m.md](feature-m.md)。
