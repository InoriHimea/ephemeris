# 参与贡献

感谢你愿意为 Ephemeris（星历）出力。本文说明怎么搭环境、改什么、怎么提交，以及哪些事**不能做**。

## 先看这里：不可动摇的红线

下面这些是项目的底线，任何 PR 都不能突破（完整条文见 [`feature.md`](feature.md)）：

- **零解锁红线（`FEAT-SAFE-01`）**：自动化只会加锁，**绝不取消**任何锁定。SDK、Wasm Host ABI、脚本引擎与 `core-hal` 不得暴露「解锁」能力。
- **Fail-Closed**：识别不确定、位置不确定、校验不一致时必须中止，不得盲点、猜测或「尽力而为」地继续。
- **只观测、不干涉**：不读写游戏内存、不修改安装包、不拦截或伪造网络通信。
- **高阶操作必须显式二次确认**：`4★/5★` 相关的强化、满破、溢出变还、圣杯与稀缺材料操作，不得改成静默执行。
- **写入类操作默认 Dry-Run**，并保持审计与 `Quota Token` 核销链路完整。

如果你的改动会放宽以上任何一条，请先开 Issue 讨论，不要直接提 PR。

## 开发环境

- Rust stable（版本要求见 [`Cargo.toml`](Cargo.toml) 的 `rust-version`），代码风格见 [`rustfmt.toml`](rustfmt.toml)。
- 构建桌面控制台需要 Flutter stable；Windows 目标需要 MSVC Build Tools。
- Linux 上可以构建并测试除 Windows 专属驱动（`nemu_ipc` / `WGC`）之外的全部内容；设备相关逻辑用 `MockReplay` 离线帧回放验证。

```bash
git clone https://github.com/InoriHimea/ephemeris.git
cd ephemeris
cargo test --workspace --all-targets
```

## 提交前必须通过的检查

CI 会强制执行下面三条，请在本地先跑一遍：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
```

插件 SDK 还要能编译到 Wasm：

```bash
cargo check -p ephemeris-plugin-sdk --target wasm32-unknown-unknown
```

改动 Flutter 控制台（`apps/windows-client`）时，请同时保证 `flutter analyze` 与 `flutter build windows --release` 通过。

## 改动指南

| 你想做的事 | 从哪里开始 |
| :--- | :--- |
| 适配新游戏 / 写插件 | [插件开发指南](docs/plugin-dev-guide.md)、[`examples/sample-plugin`](examples/sample-plugin)、[`ipc-and-plugin-abi.md`](docs/specs/ipc-and-plugin-abi.md) |
| 新增或修复设备驱动 | [`crates/core-hal`](crates/core-hal)，并给 `MockReplay` 补回归用例 |
| 改视觉识别 / 坐标 | [`crates/core-vision`](crates/core-vision)、[`vision-fgo-cn.md`](docs/specs/vision-fgo-cn.md)；**必须附对照帧或回归用例**，并保持 Fail-Closed |
| 改账本结构 | [`ledger-schema.md`](docs/specs/ledger-schema.md)，同步更新迁移与文档 |
| 改 IPC 协议 | [`core-ipc`](crates/core-ipc) 与 [`ipc-and-plugin-abi.md`](docs/specs/ipc-and-plugin-abi.md)，Rust 与 Dart 两侧模型要一起改 |
| 改架构 | 先读 [设计规格书](docs/architecture/design-spec.md) 与 [ADR](docs/architecture/adr-decisions.md)；重大变动请新增 ADR |

涉及安全护栏（拖拽降级、确认框复核、`Quota Token`、双仓新鲜度门禁等）的改动，请同时补充或更新
[`crates/core-engine/tests/security_adversarial.rs`](crates/core-engine/tests/security_adversarial.rs) 一类的对抗性测试。

### 关于测试素材

- 提交的截图、对照帧与日志**不得包含**账号名、UID、好友码、绑定码 / 密码、Token 或其他个人信息。
- 不要提交 `.db`、`.sqlite`、`logs/`、`audit_snapshots/` 等运行期数据（已在 `.gitignore` 中排除）。
- 不要提交下载的 ONNX 模型或生成的 `.ephpack` / `.epkg` 产物。

## 提交与 PR

1. Fork 后从 `main` 切出功能分支（如 `fix/mumu12-multi-display`、`feat/xxx`）。
2. 提交信息遵循 [Conventional Commits](https://www.conventionalcommits.org/)：`feat:` / `fix:` / `docs:` / `chore:` / `refactor:` / `test:`，可带范围，如 `fix(hal): …`。
3. 开 PR 指向 `main`，说明**问题、改动、验证方式**，以及**哪些没有验证**。CI（Linux 校验 + Windows 构建）全绿后才会合并。
4. 面向用户的改动请在 [`CHANGELOG.md`](CHANGELOG.md) 增加条目；**版本号与 Tag 由维护者在发版时统一处理**，请勿在 PR 中自行 bump。

### 任务与文档约定

- 未完成的任务记在 [`TODO.md`](TODO.md)，已完成并验证的归档到 [`docs/archive/todo/`](docs/archive/todo)；新特性提案记在 [`feature.md`](feature.md)。
- [`AGENTS.md`](AGENTS.md) 是给 AI 编码助手看的仓库认知说明，人类贡献者无需阅读或维护。

## 报告问题

- **Bug / 功能建议**：到 [Issues](https://github.com/InoriHimea/ephemeris/issues) 提交，请附版本号（`ephemeris-cli --version`）、设备类型与驱动通道（如 `mumu12://0`）、复现步骤与脱敏后的日志（`~/.ephemeris/logs/`）。
- **安全漏洞**：请**不要**公开提交，按 [`SECURITY.md`](SECURITY.md) 私下报告。

## 许可证

提交贡献即表示你同意按所改动部分的许可证授权：

- 核心引擎、桌面客户端与工具：[AGPL-3.0](LICENSE)；
- 插件 SDK（`ephemeris-plugin-sdk`）与官方插件：MIT 或 Apache-2.0 双协议。
