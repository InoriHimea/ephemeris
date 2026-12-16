# Ephemeris 自动化任务脚本规格设计（`FEAT-CORE-07`）

- **Schema 版本**：`ephemeris.script.v1`
- **对应需求**：[feature.md](../../feature.md) `FEAT-CORE-07`（衔接 `FEAT-FGO-15` / `FEAT-FGO-16` / `FEAT-V2-04`）
- **核心原则**：**声明式有限原语 + 宿主机强制安全护栏**（脚本只描述步骤编排，无法绕过 Rust 层的 `FEAT-SAFE-01..06` 与二次确认红线）

---

## 1. 格式选型：声明式 JSON 步骤流（`ephemeris.script.v1`）

对比嵌入式脚本语言（Lua / Rhai）与声明式 JSON 步骤流：
- **选用声明式 JSON 步骤流**：
  1. **零任意代码执行面**：脚本只能调用白名单化、类型化的高阶原语（导航、盘点、统计、按需加锁、等待、注释），天然杜绝任意系统调用、无限循环或构造“解锁卡牌”原始点击。
  2. **双向可视化编辑**：Flutter Desktop 控制台可直接渲染“步骤列表表单编辑器”与“原始 JSON 代码编辑器”双向同步，无需外部解析依赖。
  3. **与 `.epkg` Wasmtime 沙箱职责清晰**：
     - `.epkg` 负责游戏底层视觉逻辑与插件能力扩展（开发者侧、Ed25519 签名 + Fuel 沙箱）；
     - `TaskScript` 负责面向用户的日常任务编排（如「先全仓盘点 → 导出重复统计 → 执行按需加锁 Dry-Run」），易于版本化、本地导入导出，以及未来通过 Server 分发分享。

---

## 2. 数据结构与内置步骤原语

```json
{
  "schema_version": "ephemeris.script.v1",
  "id": "fgo-cn-full-audit",
  "name": "FGO 国服全仓盘点 + 重复统计",
  "version": "1.0.0",
  "game_id": "game-fgo-cn",
  "description": "自动执行 5 阶段双仓只读盘点，并输出 FEAT-FGO-15 重复数量与未锁异常报告。",
  "steps": [
    {
      "kind": "scan_inventory",
      "label": "现行所持 · 仅从者",
      "enabled": true,
      "container_id": "inventory",
      "asset_category": "servant",
      "scroll": true,
      "skip_materials": true,
      "auto_navigate": true,
      "apply_in_game_filter": true,
      "max_pages": 0
    },
    {
      "kind": "compute_duplicate_stats",
      "label": "双仓重复与未锁异常统计",
      "enabled": true,
      "servant_keep_target": 5,
      "ce_keep_target": 5,
      "cc_keep_target": 1,
      "categories": ["servant", "craft_essence"]
    }
  ]
}
```

### 支持的步骤原语（`steps[].kind`）
| `kind` | 写操作 | 说明 | 硬性安全限制 |
| :--- | :---: | :--- | :--- |
| `navigate` | 否 | 自动导航至指定仓库容器与页签（`inventory` / `second_archive`） | 失败即 fail-closed 中止 |
| `scan_inventory` | 否 | 只读单页/多页盘点（含自动导航与游戏内「仅从者」筛选） | 自动校验空结果提示与卡框存在性 |
| `compute_duplicate_stats` | 否 | 计算 `FEAT-FGO-15` 双仓重复统计与未锁异常，可选导出 JSON/CSV | 仅允许导出到安全文件扩展名 |
| `auto_lock` | 条件写 | 执行 `FEAT-FGO-16` 按需加锁（**默认 `dry_run: true`**） | 强制 5 层护栏：卡框存在 + 只加锁绝不解锁 + `0.995/0.015` + 单轮 `≤ 100` + 前后截图留证 |
| `wait` | 否 | 有限延时等待 | 硬上限 `≤ 30,000 ms`，随时响应 `F12` 急停 |
| `note` | 否 | 记录运行日志备注 | 仅写结构化日志 |

---

## 3. 校验规则、持久化与未来 Server 下发信任模型

1. **静态校验（`validate_script`）**：
   - `schema_version` 必须为 `ephemeris.script.v1`；`id` 仅允许 `[a-z0-9_-]`（1..=64 字符，杜绝路径穿越）。
   - `steps` 数量限制在 `1..=64`；所有枚举字段（容器、分类）强制白名单校验；`wait.ms ≤ 30000`；`auto_lock.max_locks_per_run ∈ 1..=100`。
   - 任何含 `auto_lock(dry_run=false)` 的脚本自动标记 `requires_write_confirmation = true`，客户端执行前必须显式确认。
2. **本地存储与导入导出**：
   - 持久化目录：`~/.ephemeris/scripts/<id>.json`（随用户目录跨版本保留）。
   - 启动时自动按需灌入内置模板（`fgo-cn-full-audit`、`fgo-cn-servants-only-scan`、`fgo-cn-safe-lock-dryrun`）。
3. **远期 Server 下发与分享（衔接 `FEAT-V2-04`）**：
   - 远端下发脚本沿用同一 `ephemeris.script.v1` Schema，后续可追加可选 `signature_ed25519` 字段；
   - **不可绕过原则**：无论本地还是远端脚本，均不能绕过 `FEAT-SAFE-01..06`、卡框存在性判定或二次确认流程。
