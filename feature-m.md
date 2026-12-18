# Ephemeris（星历）已完成功能规格归档总索引（feature-m）

- **归档规范**：本文件仅作为**按年月（`YYYY-MM`）分区的总索引**；已正式落地的功能规格说明（`FEAT-*`）按落地月份独立归档于 `docs/archive/feature/YYYY-MM.md`，保持根目录 [feature.md](feature.md) 聚焦产品宪法、安全红线与当前规划中/待演进特性。
- **关联入口**：活跃产品功能规格与红线 ➔ [feature.md](feature.md) · 已完成研发任务归档索引 ➔ [TODO-m.md](TODO-m.md) · 当前活跃待办 ➔ [TODO.md](TODO.md)
- **最近更新**：`2026-12-18`（当前工程版本：`v1.0.0-rc.35`）

---

## 按年月归档分区目录（`docs/archive/feature/`）

| 年月分区 | 归档文件 | 覆盖 `FEAT-*` 编号范围 | 核心能力归档摘要 |
| :--- | :--- | :--- | :--- |
| **2026-12** | [docs/archive/feature/2026-12.md](docs/archive/feature/2026-12.md) | `FEAT-CORE-01..07`、`FEAT-HAL-01..05`、`FEAT-UI-01..05`、`FEAT-VIS-01`、`FEAT-LEDGER-01`、`FEAT-PLUG-01..02`、`FEAT-SAFE-01..07`、`FEAT-FGO-01..16`、锁定态自动比对、`FEAT-V2-01..04` | V1 全平台核心（前后台解耦守护进程、真多开、四通道 HAL、GPU 零拷贝预览、Wasmtime `.epkg` 沙箱、7 条 Fail-Closed 安全护栏、自动化任务脚本编辑器）、FGO 国服双仓盘点/强化/卖卡/重复统计/按需加锁/灵基变还只读锁定比对，以及 V2 扩展插件族（礼物箱、友情池、无限池/3T 周回、MementoMori 日常收菜与 MuMu 12 工具集、便携配置快照备份恢复） |

---

## 归档操作约定

1. [feature.md](feature.md) 仅维护**产品定位、不可动摇的安全宪法（Non-Goals / Fail-Closed 红线）以及尚未落地的新特性提议/规划**。
2. 新特性一旦代码实现并完成全链路接入，即按落地月份归档到 `docs/archive/feature/YYYY-MM.md`（新月份新建文件），并同步更新本索引表与 [TODO-m.md](TODO-m.md)。
