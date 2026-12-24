# 分级测试计划

先确认这次改动会影响什么，再选择能验证这些行为的最低级别。涉及多个层次时叠加执行。时间为排期参考，网络状况、Rust 编译缓存和资源规模都会影响实际耗时。

| 级别 | 适用改动 | 验证内容 | 时间、计算、下载与人工成本 |
| --- | --- | --- | --- |
| L0 静态检查 | 文档、忽略规则、所有提交 | 暂存差异、相对链接、文件范围、`cargo fmt` 排版、语法与工作流校验 | `< 3 秒`，极低 CPU，零下载，零人工 |
| L1 快速与单元测试 | Rust 核心 Crate、脚本、网页加载器、打包、服务器、中继、CI | `cargo clippy`（原生与 wasm32）、`cargo test --workspace`、Python `unittest`、Node `*.test.cjs`、联机中继合成测试。[手动 CI](#手动-ci) 默认覆盖本级除 wasm32 clippy 以外的项目 | 增量 `3–10 秒`（冷启动约 30–50 秒），`< 600 MiB` 内存，首次安装纯 Rust/Python/Node 依赖联网，零人工 |
| L2 跨端产物构建校验 | Wasm ABI、加载器、渲染/音频后端、构建编排脚本 | `python tools/build_engine.py --release --qa --desktop-check`，验证 Wasm 体积、导入导出与产物同步。CI 需开启 `build_wasm`，同时补上 wasm32 clippy | 增量 `2–5 秒`（全量 LTO 约 12–25 秒），`< 700 MiB` 内存，首次安装 `wasm32-unknown-unknown` 约 30 MiB，零人工 |
| L2.5 本地全资产与战斗矩阵 | 玩法、AI、关卡、数据解析或联机协议改动 | 无头招式、闯关、视觉抽样与四协议联机回归 | 原生多核秒级；Node Wasm 全量矩阵数分钟，高 CPU，需本机 `dist/`，低人工 |
| L3 `ego-browser` 与真机联调 | 版本切换、实际资源、输入、音频、渲染、场景 | 启动本地服务并使用 `ego-browser` 实测完整交互路径 | `8–15 分钟`，中内存，仅访问本机回环零外网下载，中人工观察与截图复核 |

## L0 与 L1

从仓库根目录运行。首次安装见 [README](../README.md#安装)。快速测试需要 Python 3.12、Node.js 24 与 Rust 工具链，Rust 版本、组件和 Wasm 目标由 [rust-toolchain.toml](../rust-toolchain.toml) 固定，`rustup` 会按需安装。合成测试用的位图、合成 PE 二进制与数据索引全部在临时目录生成，不读取本地游戏资源。

```bash
git diff --cached --check
git ls-files --cached --ignored --exclude-standard
git check-ignore .worktree/probe resources/ dist/ target/ .env
cargo fmt --all -- --check
python -m compileall -q tools tests
python -m unittest discover -s tests -v
node --test tests/*.test.cjs
node --check web/lf2_loader.js
node --check web/online.js
for script in relay/*.mjs tests/qa_*.cjs tools/qa_*.cjs; do node --check "$script"; done
npm ci --prefix relay --ignore-scripts --no-audit --no-fund
npm test --prefix relay
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy -p lf2-wasm --target wasm32-unknown-unknown --locked -- -D warnings
cargo clippy -p lf2-wasm --target wasm32-unknown-unknown --features qa --locked -- -D warnings
cargo test --workspace --locked
```

第二条命令应无输出，第三条应列出所有探测路径，`cargo fmt` 应零差异，三遍 `cargo clippy` 应零告警。两遍 wasm32 检查覆盖原生目标编译不到的 FFI 代码。规则集见根目录 [Cargo.toml](../Cargo.toml) 的 `[workspace.lints]`，测试代码的例外见 [clippy.toml](../clippy.toml)。修改工作流后可用 `actionlint .github/workflows/ci.yml` 检查语法和表达式。修改文档后检查页内锚点、相对链接和示例命令。

在 Linux 上编译 `lf2-desktop` 需先安装 ALSA 开发库，Ubuntu 的包名是 `libasound2-dev`。

Python 脚本读写文本、与子进程交换文本时都要显式指定 `encoding="utf-8"`，命令行入口先调用 [tools/console.py](../tools/console.py) 的 `use_utf8_output()`，避免在 Windows 旧代码页下输出中文时崩溃。设置 `PYTHONIOENCODING=cp1252` 后运行单元测试，可在任何系统上模拟这种控制台。

## L2

`wasm32-unknown-unknown` 目标由 `rust-toolchain.toml` 声明，未经 `rustup` 管理的环境需自行安装。可选安装 `wasm-opt`，然后执行以下命令：

```bash
python tools/build_engine.py --release --qa --desktop-check
cmp web/index.html dist/index.html
cmp web/online.js dist/online.js
cmp web/lf2_loader.js dist/lf2_kate.js
node --check dist/lf2_kate.js
node --check target/qa/qa.cjs
node --check target/qa/qa_skills.cjs
node -e '
  const fs = require("fs");
  for (const p of ["dist/lf2_kate.wasm", "target/qa/qa.wasm"]) {
    const m = new WebAssembly.Module(fs.readFileSync(p));
    console.log(p, "imports:", WebAssembly.Module.imports(m).length, "exports:", WebAssembly.Module.exports(m).length);
  }
'
```

核对退出码、四个 `dist/` 产物、`target/qa/` 垫片以及 Wasm 导入导出契约与 [web/lf2_loader.js](../web/lf2_loader.js) 一致。需要验证桌面可执行文件链接时将 `--desktop-check` 替换为 `--desktop`。

## L3

1. 按[资源说明](resources.md)准备本地数据。改动打包脚本时在独立输出目录验证重建，核对五份清单引用的文件大小、摘要和背景音乐路径。
2. 运行 `python tools/server.py`，用 `ego-browser` 打开 [本地首页](http://127.0.0.1:18765/)。记录浏览器、版本参数和初始状态。
3. 依次检查 `ver1`、`ver2`、`ver3`、`ntsd`、`vanilla`。每次等待状态栏切换至目标版本并显示角色和地图，检查页面是否停留在资源挂载错误。
4. 从原版进入第一关，确认状态栏显示战斗中和 `Lion Forest`。涉及输入或声音时另测键位、焦点、试音、电平表、`setSinkId` 和切换后的背景音乐。未实测的路径要明确注明。
5. 涉及变身渲染时，分别直接选择觉醒凯特和从普通凯特变身，等出场闪烁结束后向左、向右各用一次防、前、攻。检查集气时角色、光圈和进度条，确认释放后仍可正常移动。
6. 涉及功能键时，按 [功能键表](../README.md#游戏功能键) 逐项对照按钮与组合键，确认 F1 暂停同步配乐，F2 推进后仍暂停，F7 恢复时配乐不断。先验证 F6–F9，再确认 F3 锁定和新一局重置。用全新页面从菜单进入普通闯关，检查解锁前后、清敌确认、搜索框焦点、全屏和窄屏布局。
7. 关闭测试页和服务，只在 PR 中记录必要的脱敏证据。

## 本地战斗回归

大批量改动判定、变身、招式表或闯关时，参考[战斗回归步骤](gameplay-tests.md)追加沙包与闯关验证。先按版本抽查，再并行跑完整矩阵，留出数分钟至数十分钟 CPU 时间。无头引擎不检查画面与声音，保留上面的浏览器检查。

## 联机回归

- L1 在根目录执行 `npm ci --prefix relay --ignore-scripts --no-fund --no-audit`、`npm test --prefix relay` 和 `node --check web/online.js`。单机临时端口的四协议同房、重连、超时、不同步、乱序和模拟延迟测试只用合成命令，无需游戏数据，安装后约一秒。
- L2 按前文运行 `python tools/build_engine.py --release --qa`。实际玩法验证需本地资源，留出几分钟 CPU 和四个独立 Wasm 实例的内存。
- L3 按[联机指南](online.md)用 `ego-browser` 分别开 2–4 个页面。检查双方输入、敌我血条、选角、地图、电脑补位、闯关、波次、结算和再开。对局期间刷新一个页面，核对其余页面暂停、恢复后帧号继续以及原席位仍能移动。离开后检查 `/healthz`。跨设备与真实公网延迟另记。

```bash
for ed in vanilla ver1 ver2 ver3 ntsd; do
  node tests/qa_online.cjs "$ed" 10000 || break
done
node relay/qa-wasm.mjs
node relay/qa-wasm.mjs --long
```

第一项对每版四种配置逐帧比较两端。第二项让真实 HTTP、WS、TCP 和 UDP 连接加入同一个房间，中途换新实例重放。第三项加速中继时钟，覆盖跨包重放与持续轮询。这些测试不测图像、声音或真实网络手感。

## 手动 CI

[工作流](../.github/workflows/ci.yml)只有 `workflow_dispatch` 触发器，推送、PR 和定时任务都不会启动它。L2.5 与 L3 只在本机进行。

| 输入项 | 默认 | 作用 | 作业耗时（冷缓存 / 热缓存） |
| --- | --- | --- | --- |
| 无需开启 | 始终运行 | 快速检查：工具链版本、忽略规则、Python、网页脚本、联机中继和除 `lf2-desktop` 外的 Rust 测试 | 约 80 秒 / 50 秒 |
| `lint` | 开 | 在快速检查中运行 `cargo fmt` 与 clippy，同时控制桌面端和 Wasm 作业里的 clippy | 已计入各作业 |
| `desktop` | 开 | 安装 `libasound2-dev`，对 `lf2-desktop` 运行 clippy 与测试，与快速检查并行 | 约 110 秒 / 45–70 秒 |
| `build_wasm` | 关 | 快速检查通过后运行两遍 wasm32 clippy 与 L2 全部步骤 | 约 105 秒 / 50 秒 |
| `os_matrix` | 关 | 快速检查在 macOS 与 Windows 上也各跑一遍，桌面端与 Wasm 作业仍只用 Linux。任一系统失败都会跳过 Wasm 作业 | 冷缓存 macOS 约 110 秒、Windows 约 170 秒，三个系统并行 |

```bash
# 默认：快速检查、lint 与桌面端
gh workflow run ci.yml --ref main
# 改动 Wasm ABI、加载器、渲染或构建脚本时追加 L2
gh workflow run ci.yml --ref main -f build_wasm=true
# 改动网络、文件路径等平台相关代码，或升级工具链时追加多平台
gh workflow run ci.yml --ref main -f os_matrix=true
# 只看测试结果，跳过 lint 与桌面端
gh workflow run ci.yml --ref main -f lint=false -f desktop=false
```

用 `gh run watch` 跟踪进度，用 `gh run view <运行编号> --log-failed` 查看失败日志。快速检查中的各项互相独立，前一项失败后仍会执行其余项目。

本地用 `--workspace` 一次检查全部 crate。CI 把 `lf2-desktop` 拆到独立作业，两个作业合起来的覆盖范围与本地相同。L0 的暂存差异检查只适用于本地。

工具链版本同时写在 `rust-toolchain.toml` 和工作流的 `RUST_TOOLCHAIN`，升级时一起修改，快速检查会核对两处是否一致。所有 action 按完整提交固定。Rust、pip 和 npm 依赖均有缓存，工作区自身的 crate 每次重新编译。GitHub 按分支隔离缓存，工作分支只能复用自己和 `main` 的缓存，合并依赖变更后在 `main` 上运行一次即可供后续分支复用。

### 用 CI 分担验证

- **合并前**：L1 与 L2 的全量验证可以交给工作分支上的手动 CI，本机只跑 L0 和与改动直接相关的用例。CI 验证的提交就是准备合并的提交，之后又改了代码要重新触发，只改文档时补跑 L0。L2.5、L3 与性能专项仍在本机完成。
- **合并时**：分支落后于 `main` 但没有冲突时直接合并，不必先合入 `main` 重测。出现冲突时才合入最新 `main`，解决后重新测试。
- **合并后**：在 `main` 上运行一次下面第二条命令，检查合并后的整体结果，同时更新供各分支使用的缓存。失败时先修复 `main`，再合并其他分支。

```bash
gh workflow run ci.yml --ref "$BRANCH" -f build_wasm=true
gh workflow run ci.yml --ref main -f build_wasm=true
```

PR 或 MR 中按级别注明执行环境、步骤、实际结果、失败原因与修复后的复测情况。明确列出跳过的项目和原因，结论只覆盖已经验证的行为。
