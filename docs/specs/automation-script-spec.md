# Ephemeris 自动化任务脚本规格设计（`FEAT-CORE-07`）

- **Schema 版本**：`ephemeris.script.v1` / `ephemeris.script.v2`（向下兼容 `v1`）
- **对应需求**：[feature.md](../../feature.md) `FEAT-CORE-07`（衔接 `FEAT-FGO-15` / `FEAT-FGO-16` / `FEAT-V2-04` / `MM-SCRIPT-01`）
- **核心原则**：**声明式有限原语 + 视觉元素自动裁剪编排 + 宿主机强制安全护栏**（脚本只描述元素条件与受控动作编排，无法绕过 Rust 层的 `FEAT-SAFE-01..06`、游戏禁区与零付费货币红线）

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
| `ui_action` | 条件写 | 基于裁剪元素的视觉动作（`tap_element` / `tap_element_center` / `wait_element` / `tap_outside_dismiss`），可选 `ai_fallback_on_fail`（默认开启，仅当全局开启 AI 异常恢复时生效） | 强制禁区拦截、`protect_paid_currency: true` 零花钻护栏、字形局部对比度 NCC 匹配与 `F12` 急停 |
| `if_condition` | 由分支决定 | 基于裁剪元素、区域探针或 AI 视觉判断的条件分支（`element_present` / `red_dot_present` / `no_paid_diamond` / `region_active` / `ai_judge`），支持 `all` / `any` / `negate` 与 `then_steps` / `else_steps` | 嵌套深度 `≤ 3`、单组条件 `≤ 8`、总节点数 `≤ 128` |
| `priority_loop` | 由分支决定 | 有界优先级循环块（按序匹配第一条命中的规则并执行子动作，支持 `break_after` 退出及可选 `ai_fallback_when_stuck` 卡住解困） | 硬上限 `max_rounds ∈ 1..=25` 防死循环，每轮前响应 `F12` 急停 |
| `ai_decision` | 由模式决定 | AI 辅助动态判断节点：支持 `branch`（向多模态模型发送全屏 + 可选聚焦裁剪元素做 YES/NO 条件分支）与 `assist_action`（AI 建议单步安全点击/等待/跳过，默认 `dry_run: true`） | `on_unavailable` 默认 `abort`（可选 `no_branch` / `skip`）；单次运行显式 AI 调用 `≤ 10` 次；所有建议坐标强制经 Rust 禁区与零花钻护栏二次校验 |

### 画面截取、元素自动裁剪与单文件分享包（`v2` 扩展）
- **按游戏截取与自动提取（`script.capture_and_extract`）**：自动绑定对应游戏的 MuMu 12 独立虚拟屏（`fgo` / `mm` / `pcr`），归一化保存为 `1920×1080` PNG，并由 `core-vision::element_extractor` 自动检测裁剪 4 类候选元素（`button` 操作按钮、`title_header` 弹窗/页面标题、`badge_indicator` 红点角标、`price_guard` 钻石价格区），同时标注禁区碰撞状态；支持画布鼠标拖拽手动框选（`script.crop_element`）。
- **本地存储与单文件分享（`script.export_bundle` / `script.import_bundle`）**：日常编辑时裁剪小图保存于 `~/.ephemeris/script_assets/elements/<game_id>/<id>.{png,json}`；导出 `.ephscript.json` 分享包时自动将引用的裁剪 PNG 内嵌至 `elements[].inline_png_base64`，导入时自动校验 PNG 尺寸与禁区并解包入库。
- **可选 AI 异常恢复与动态判断节点（`ai_decision` / `ai_judge`）**：
  1. **仅在用户已配置并启用 AI 辅助时生效**：读取 `~/.ephemeris/ai_config.json`；当 `enabled && enable_error_recovery` 开启时，`ui_action`（模板未命中）或 `priority_loop`（整轮无规则命中）可自动请求视觉模型判断「是否被意外弹窗遮挡需单步关闭」或「今日已领完可安全跳过」，单次运行自动恢复次数严格受 `max_recovery_attempts`（`≤ 5`）限制。
  2. **编辑器动态节点**：可在三栏工作台直接插入 `ai_decision` 步骤或 `ai_judge` 条件（可绑定某个裁剪元素作为高分辨率局部聚焦图，连同 `1920×1080` 全屏图一并送检），并可配置 AI 未启用时的降级行为（`abort` Fail-Closed / `no_branch` 走否分支 / `skip` 安全跳过）。
  3. **宿主机确定性护栏不可绕过**：AI 返回的任何 `tap` 建议均强制经过 `validate_script_ai_action`（`risk_level == "safe"`、抽卡/购买/出售/解锁关键词黑名单、屏幕安全边界 `20..1900 × 20..1060`、当前游戏禁区矩形拦截）以及 `verify_point_zero_paid_currency` 零付费货币颜色护栏校验后方可执行。

---

## 3. 校验规则、持久化与未来 Server 下发信任模型

1. **静态校验（`validate_script`）**：
   - `schema_version` 必须为 `ephemeris.script.v1` 或 `ephemeris.script.v2`；`id` 仅允许 `[a-z0-9_-]`（1..=64 字符，杜绝路径穿越）。
   - `steps` 顶层数量限制在 `1..=64`，含嵌套子步骤总节点数 `≤ 128`，控制流嵌套深度 `≤ 3`；所有枚举字段（容器、分类、AI 模式与降级策略）强制白名单校验；`wait.ms ≤ 30000`；`auto_lock.max_locks_per_run ∈ 1..=100`；`priority_loop.max_rounds ∈ 1..=25`；`ai_decision.prompt` 与 `ai_judge.prompt` 长度限制在 `1..=600` 字符。
   - 任何含 `auto_lock(dry_run=false)`、`ui_action(dry_run=false)` 或 `ai_decision(mode="assist_action", dry_run=false)` 的脚本自动标记 `requires_write_confirmation = true`，客户端执行前必须显式确认。
2. **本地存储与导入导出**：
   - 持久化目录：`~/.ephemeris/scripts/<id>.json`（随用户目录跨版本保留）。
   - 启动时自动按需灌入内置模板（`fgo-cn-full-audit`、`fgo-cn-servants-only-scan`、`fgo-cn-safe-lock-dryrun`）。
3. **远期 Server 下发与分享（衔接 `FEAT-V2-04`）**：
   - 远端下发脚本沿用同一 `ephemeris.script.v1` Schema，后续可追加可选 `signature_ed25519` 字段；
   - **不可绕过原则**：无论本地还是远端脚本，均不能绕过 `FEAT-SAFE-01..06`、卡框存在性判定或二次确认流程。
