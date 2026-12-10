# Ephemeris 底层规格书（一）：通用多账号 SQLite 账本与安全配额协议 (`core-ledger`)

- **所属基线**：`spec-v1.1.0`
- **归属模块**：`crates/core-ledger`
- **存储引擎**：SQLite 3（强制启用 `PRAGMA journal_mode = WAL;`、`PRAGMA foreign_keys = ON;`、`PRAGMA synchronous = NORMAL;`、`PRAGMA busy_timeout = 5000;`）
- **核心目标**：以 100% 游戏无关的通用资产表支撑多开并发与多游戏演进，从数据库约束与状态机层面落实 **Fail-Closed 默认安全绝不越界** 与 **两级安全执行（低阶全自动 + 高阶显式二次确认）**。

---

## 一、 并发隔离与物理分区不变量

1. **账号档案隔离（Account Isolation）**：
   - 所有动态业务表均强制携带 `account_profile_id` 外键，任何盘点快照、保留水位、待办高阶操作、配额令牌与审计日志严禁跨 `account_profile_id` 读写。
   - 多开并发时（如 `MuMu-0` 与 `MuMu-1` 同时运行），`ephemerisd` 共享单一 SQLite 连接池（WAL 并发读 + 串行微事务写），并在内存中按 `account_profile_id` 持有互斥写锁，确保单账号内的“盘点 ➔ 算配额 ➔ 签发令牌 ➔ 核销”具备严格线性一致性。
2. **双仓新鲜度前置锁（Freshness Gate）**：
   - 任何需要全局资产对账的插件（如 FGO 高星从者/礼装变还），必须验证该账号在其游戏定义的**全部必需容器**（如 FGO 的 `inventory` 与 `second_archive`）均存在状态为 `COMPLETED` 且在有效期（默认 `24h`，或本轮盘点会话内）的最新快照；任一必需容器缺失或过期，配额计算函数必须物理返回 `0`。

---

## 二、 SQLite 完整表结构 DDL（Schema v1）

### 2.1 设备与多账号配置档案（`account_profiles`）

```sql
CREATE TABLE account_profiles (
    account_profile_id TEXT PRIMARY KEY,              -- UUIDv7，全局唯一账号档案 ID
    display_name       TEXT NOT NULL,                 -- 用户自定义名称，如 "FGO国服-主号" / "方舟官服-小号"
    game_id            TEXT NOT NULL,                 -- 游戏底座 ID，如 "game-fgo-cn" / "game-arknights-cn"
    device_driver      TEXT NOT NULL CHECK (
                           device_driver IN ('mumu12', 'ldplayer9', 'android_direct', 'mock_replay')
                       ),
    device_uri         TEXT NOT NULL,                 -- 如 "mumu12://0" / "ldplayer9://1" / "adb://R5CR1234" / "mock:///path"
    plugin_configs_json TEXT NOT NULL DEFAULT '{}',   -- 该档案下各插件的 JSON 配置（按 plugin_id 索引）
    created_at         INTEGER NOT NULL,              -- Unix epoch milliseconds
    updated_at         INTEGER NOT NULL
);

CREATE INDEX idx_profiles_game ON account_profiles(game_id);
```

### 2.2 静态静态图鉴与特征目录（`asset_catalog`）

由各游戏的 `asset-builder` 或 CDN 特征包导入（只读元数据，多账号共享，按 `(game_id, asset_id)` 唯一）：

```sql
CREATE TABLE asset_catalog (
    game_id            TEXT NOT NULL,                 -- 如 "game-fgo-cn"
    asset_id           TEXT NOT NULL,                 -- 游戏内唯一资产 ID，如 FGO "svt:100100" / "ce:9400010" / "exp:9700500"
    asset_category     TEXT NOT NULL,                 -- 游戏自定义分类，如 "servant" / "craft_essence" / "exp" / "ce_exp"
    rarity             INTEGER NOT NULL,              -- 稀有度（1..5）
    display_name       TEXT NOT NULL,                 -- 简中名称，如 "阿尔托莉雅·潘德拉贡" / "黑之圣杯"
    icon_hash          TEXT NOT NULL,                 -- 图标特征包中的检索指纹/版本号
    hard_protected     INTEGER NOT NULL DEFAULT 0 CHECK (hard_protected IN (0, 1)),
                                                      -- 静态硬保护标记（如友情池稀有从者、羁绊/情人节/纪念礼装）
    protection_reason  TEXT,                          -- 硬保护原因说明，用于 UI 看板悬停提示
    meta_json          TEXT NOT NULL DEFAULT '{}',    -- 游戏扩展元数据（见下文 FGO JSON 约定）
    pack_version       TEXT NOT NULL,                 -- 来源特征包版本，如 "fgo-cn-20261210"
    updated_at         INTEGER NOT NULL,
    PRIMARY KEY (game_id, asset_id)
);

CREATE INDEX idx_catalog_cat_rarity ON asset_catalog(game_id, asset_category, rarity);
```

> **FGO 国服 `asset_catalog.meta_json` 约定字段示例**：
> ```json
> {
>   "collection_no": 2,
>   "class_id": "saber",
>   "obtain_source": "gacha",            // "gacha" | "welfare" | "fp_rare" | "fp_common" | "story" | "bond" | "valentine" | "commemorative"
>   "burn_rare_prism": 1,                // 变还可得金方块数（活动赠送/巡灵 4★ 从者与全部 5★ 礼装均为 0）
>   "burn_mana_prism": 3,                // 变还可得绿方块数
>   "clairvoyance_events": [             // 国服千里眼未来 12 个月活动加成列表（空数组表示未来 1 年无活动加成）
>     { "jp_event_id": 80452, "est_cn_date": "2027-04", "name": "奏章联动复刻" }
>   ]
> }
> ```

### 2.3 仓库盘点快照头表（`warehouse_snapshots`）

每次扫描一个容器（如 FGO 的 `inventory` 或 `second_archive`）生成一条快照记录：

```sql
CREATE TABLE warehouse_snapshots (
    snapshot_id        TEXT PRIMARY KEY,              -- UUIDv7
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    game_id            TEXT NOT NULL,
    container_id       TEXT NOT NULL,                 -- 通用容器 ID，FGO 为 "inventory" / "second_archive"
    asset_category     TEXT NOT NULL,                 -- 扫描大类，FGO 为 "servant" / "craft_essence"
    status             TEXT NOT NULL CHECK (status IN ('IN_PROGRESS', 'COMPLETED', 'ABORTED')),
    scanned_count      INTEGER NOT NULL DEFAULT 0,    -- 实际识别并落库卡片数
    unknown_count      INTEGER NOT NULL DEFAULT 0,    -- 置信度 < 99.5% 被跳过的未知卡片数
    started_at         INTEGER NOT NULL,
    completed_at       INTEGER
);

CREATE INDEX idx_snapshots_latest
    ON warehouse_snapshots(account_profile_id, container_id, asset_category, status, completed_at DESC);
```

### 2.4 通用持仓资产明细表（`assets`）

存储最新一次有效盘点到的具体卡牌/道具实例状态：

```sql
CREATE TABLE assets (
    instance_uid       TEXT PRIMARY KEY,              -- 本次盘点生成的实例唯一 ID（UUIDv7）
    snapshot_id        TEXT NOT NULL REFERENCES warehouse_snapshots(snapshot_id) ON DELETE CASCADE,
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    game_id            TEXT NOT NULL,
    container_id       TEXT NOT NULL,                 -- "inventory" | "second_archive" | 其他游戏容器
    asset_id           TEXT NOT NULL,                 -- 对应 asset_catalog.asset_id（未知卡记为 "__unknown__"）
    asset_category     TEXT NOT NULL,
    rarity             INTEGER NOT NULL DEFAULT 0,
    is_locked          INTEGER NOT NULL DEFAULT 1 CHECK (is_locked IN (0, 1)),
                                                      -- Fail-Closed 默认值 1（存疑视作已锁定！）
    confidence         REAL NOT NULL,                 -- 视觉匹配置信度 [0.0, 1.0]，< 0.995 严禁进入写入计划
    grid_order_index   INTEGER NOT NULL,              -- 扫描顺序索引（用于辅助调试与跨屏去重追溯）
    attrs_json         TEXT NOT NULL DEFAULT '{}',    -- 游戏特定实例属性
    captured_at        INTEGER NOT NULL
);

CREATE INDEX idx_assets_lookup
    ON assets(account_profile_id, container_id, asset_id, is_locked);
CREATE INDEX idx_assets_snapshot
    ON assets(snapshot_id);
```

> **FGO 国服 `assets.attrs_json` 约定字段示例**：
> ```json
> {
>   "level": 90,
>   "np_level": 5,           // 从者专属：1..5（未在【宝具等级】视图识别时为 null）
>   "is_mlb": true,          // 礼装专属：右下角满破金星 ★
>   "is_equipped": false,    // 右上角 E 标志
>   "is_dimmed": false       // 灰显不可选遮罩
> }
> ```

### 2.5 用户保留水位与单卡白名单策略表（`retention_policies`）

支持“全局默认规则 + 单张 `asset_id` 精细覆盖”（特别用于 5★ 礼装白名单、拐/插件从者额外保留复制人数 `M`、4★ 礼装保留满破数 `N`）：

```sql
CREATE TABLE retention_policies (
    policy_id          TEXT PRIMARY KEY,              -- UUIDv7
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    game_id            TEXT NOT NULL,
    scope              TEXT NOT NULL CHECK (scope IN ('CATEGORY_DEFAULT', 'ASSET_OVERRIDE')),
    target_key         TEXT NOT NULL,                 -- CATEGORY_DEFAULT 时为分类名；ASSET_OVERRIDE 时为 asset_id
    action_policy      TEXT NOT NULL CHECK (
                           action_policy IN ('PROTECT_ALWAYS', 'ALLOW_ENHANCE', 'ALLOW_BURN_OVERFLOW', 'FEED_CE_BOMB')
                       ),
    keep_maxed_copies  INTEGER NOT NULL DEFAULT 1,    -- 需保底保留的锁定满宝/满破张数（如 4★礼装 N=2）
    keep_extra_copies  INTEGER NOT NULL DEFAULT 0,    -- 额外保留未满破/Lv.1 复制人数 M（如插件拐从者 M=1）
    require_confirm    INTEGER NOT NULL DEFAULT 1 CHECK (require_confirm IN (0, 1)),
                                                      -- 高阶资产强制为 1，不可绕过
    updated_at         INTEGER NOT NULL,
    UNIQUE (account_profile_id, scope, target_key)
);
```

### 2.6 高阶待办确认队列（`pending_high_tier_actions`）

落实 **两级安全执行模型（`ADR-012`）**：所有 `4★/5★` 从者升宝、礼装满破、溢出变还以及圣杯/结晶等稀缺材料操作，必须先落入本表，由 Flutter 资产看板高亮渲染，经用户逐条/逐批点击二次确认后，才转为签发 `Quota Token` 执行。

```sql
CREATE TABLE pending_high_tier_actions (
    action_id          TEXT PRIMARY KEY,              -- UUIDv7
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    game_id            TEXT NOT NULL,
    plugin_id          TEXT NOT NULL,                 -- 发起插件，如 "fgo-card-seller" / "fgo-card-enhancer"
    action_type        TEXT NOT NULL CHECK (
                           action_type IN (
                               'HIGH_STAR_NP_UPGRADE',
                               'HIGH_STAR_CE_MLB',
                               'HIGH_STAR_BURN_OVERFLOW',
                               'RARE_MATERIAL_USE'    -- 圣杯 / 传承结晶 / 金芙芙等高阶稀缺素材
                           )
                       ),
    asset_id           TEXT NOT NULL,
    planned_qty        INTEGER NOT NULL CHECK (planned_qty > 0),
    evidence_json      TEXT NOT NULL,                 -- 双仓依据快照（例如：现行所持 NP5×1、保管室×0、未锁 Lv.1×2）
    status             TEXT NOT NULL CHECK (
                           status IN ('PENDING_USER_REVIEW', 'APPROVED', 'EXECUTING', 'COMPLETED', 'REJECTED', 'EXPIRED')
                       ),
    snapshot_guard_ids TEXT NOT NULL,                 -- 依赖的双仓 snapshot_id JSON 数组；若重新盘点则旧待办自动 EXPIRED
    created_at         INTEGER NOT NULL,
    reviewed_at        INTEGER,
    expires_at         INTEGER NOT NULL
);

CREATE INDEX idx_pending_actions_ui
    ON pending_high_tier_actions(account_profile_id, status, created_at DESC);
```

### 2.7 一次性安全配额令牌表（`quota_tokens`）

任何涉及资产消耗/变还的写入操作（尤其是高阶二级动作），在物理点击前均须校验并原子核销 `quota_tokens`：

```sql
CREATE TABLE quota_tokens (
    token_id           TEXT PRIMARY KEY,              -- UUIDv7
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    session_id         TEXT NOT NULL,                 -- 绑定到具体执行会话，跨会话无效
    action_id          TEXT REFERENCES pending_high_tier_actions(action_id),
                                                      -- 二级高阶动作必填；一级低阶全自动可为空
    operation_kind     TEXT NOT NULL CHECK (
                           operation_kind IN ('BURN', 'FEED_EXP', 'FEED_CE_BOMB', 'NP_UPGRADE', 'CE_MLB', 'RARE_MAT')
                       ),
    asset_id           TEXT NOT NULL,
    authorized_qty     INTEGER NOT NULL CHECK (authorized_qty > 0),
    consumed_qty       INTEGER NOT NULL DEFAULT 0 CHECK (consumed_qty >= 0 AND consumed_qty <= authorized_qty),
    status             TEXT NOT NULL CHECK (status IN ('ISSUED', 'EXHAUSTED', 'REVOKED', 'EXPIRED')),
    issued_at          INTEGER NOT NULL,
    expires_at         INTEGER NOT NULL               -- 默认签发后 15 分钟自动失效，防止陈旧令牌被复用
);

CREATE INDEX idx_tokens_active
    ON quota_tokens(account_profile_id, session_id, asset_id, status);
```

### 2.8 定时巡检任务表（`cron_schedules`）

支撑 `ephemerisd` 内置 Cron 调度器按账号档案独立配置每日维护任务：

```sql
CREATE TABLE cron_schedules (
    schedule_id        TEXT PRIMARY KEY,              -- UUIDv7
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    cron_expr          TEXT NOT NULL,                 -- 标准 5 位 Cron，如 "0 4,16 * * *"
    timezone           TEXT NOT NULL DEFAULT 'Asia/Shanghai',
    plugin_pipeline    TEXT NOT NULL,                 -- 顺序执行的插件任务链 JSON 数组
    enabled            INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    last_run_at        INTEGER,
    last_status        TEXT,
    next_run_at        INTEGER
);
```

### 2.9 500 条滚动审计归档表（`audit_logs`）

记录每一次资产变动与熔断事件，并强制关联游戏确认弹窗高清截图路径：

```sql
CREATE TABLE audit_logs (
    audit_id           INTEGER PRIMARY KEY AUTOINCREMENT,
    account_profile_id TEXT NOT NULL REFERENCES account_profiles(account_profile_id) ON DELETE CASCADE,
    session_id         TEXT NOT NULL,
    plugin_id          TEXT NOT NULL,
    event_type         TEXT NOT NULL CHECK (
                           event_type IN (
                               'SCAN_COMPLETED',
                               'LOW_TIER_COMMIT',
                               'HIGH_TIER_APPROVED',
                               'HIGH_TIER_COMMIT',
                               'DRAG_FALLBACK_TO_TAP',
                               'PANIC_STOP_MISMATCH',
                               'PANIC_STOP_MANUAL'
                           )
                       ),
    summary_text       TEXT NOT NULL,                 -- 人类可读摘要，如 "变还 3★礼装×18，确认框 1:1 复核通过"
    expected_items_json TEXT NOT NULL DEFAULT '[]',   -- 本轮拟操作 (asset_id, qty) 列表
    verified_items_json TEXT NOT NULL DEFAULT '[]',   -- 游戏最终确认弹窗二次扫描识别到的实际列表
    screenshot_relpath TEXT,                          -- 本地相对路径，如 "audit_snapshots/<profile>/<audit_id>.png"
    created_at         INTEGER NOT NULL
);

CREATE INDEX idx_audit_rolling ON audit_logs(account_profile_id, audit_id DESC);
```

---

## 三、 `Quota Token` 与高阶确认状态机

```mermaid
stateDiagram-v2
    [*] --> PENDING_USER_REVIEW: 双仓盘点完成且检测到高阶待办
    PENDING_USER_REVIEW --> EXPIRED: 重新盘点或超过有效期
    PENDING_USER_REVIEW --> REJECTED: 用户在看板点击忽略/拒绝
    PENDING_USER_REVIEW --> APPROVED: 用户审阅双仓依据并点击二次确认按钮

    APPROVED --> ISSUED: core-ledger 签发一次性 Quota Token (TTL=15m)
    ISSUED --> ISSUED: 每选中 1 张卡，原子执行 consumed_qty += 1
    ISSUED --> EXHAUSTED: consumed_qty == authorized_qty (物理阻断继续选卡)
    ISSUED --> REVOKED: 确认框 1:1 复核偏差 / F12 急停 / 超时

    EXHAUSTED --> [*]: 确认框复核通过并写入 audit_logs
    REVOKED --> [*]: Panic Stop 停机 + 保存现场截图 + Toast/Webhook 告警
```

### 3.1 核销与熔断硬规则
1. **单次点击前校验（Pre-Tap Guard）**：引擎拟点击任何卡牌格前，须调用 `ledger.try_consume_quota(token_id, asset_id, 1)`；若返回 `Err(QuotaExhausted | TokenExpired | AssetMismatch)`，引擎立即中止当前选择流，绝不发送底层 `tap` 指令。
2. **确认弹窗集合全等校验（Two-Stage Commit）**：
   - 将本轮所有已核销的 `(asset_id, count)` 聚合为期望多重集 `Expected`；
   - 独立扫描游戏确认弹窗中的缩略图得到 `Actual`；
   - 仅当 `Expected == Actual` 且所有缩略图置信度 `≥ 0.995` 时，方允许推进确认动作；否则立即调用 `ledger.revoke_session_tokens(session_id)`，保存确认框截图写入 `audit_logs (PANIC_STOP_MISMATCH)` 并触发停机告警。
3. **500 条滚动清理策略**：
   - 每次插入新 `audit_logs` 记录后，在后台微事务中检查同一 `account_profile_id` 的记录总数；
   - 若超过 `500` 条，删除最旧的超出记录，并同步安全删除其关联的 `audit_snapshots/<profile>/<audit_id>.png` 磁盘文件，防止长期挂机撑爆硬盘。
