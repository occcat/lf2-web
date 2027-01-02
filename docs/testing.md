# 分级测试计划

先确认这次改动会影响什么，再选择能验证这些行为的最低级别。涉及多个层次时叠加执行。时间为排期参考，网络状况、Rust 编译缓存和资源规模都会影响实际耗时。L1 与 L2 的耗时取自手动 CI 的 Linux 运行器。

| 级别 | 适用改动 | 验证内容 | 时间、计算、下载与人工成本 |
| --- | --- | --- | --- |
| L0 静态检查 | 文档、忽略规则、所有提交 | 暂存差异、相对链接、文件范围、`cargo fmt` 排版、语法与工作流校验 | `< 3 秒`，极低 CPU，零下载，零人工 |
| L1 快速与单元测试 | Rust 核心 Crate、脚本、网页加载器、打包、服务器、中继、CI | `cargo clippy`（原生与 wasm32）、`cargo test --workspace`（含[黄金哈希](gameplay-tests.md#黄金哈希)的原生比对）、Python `unittest`、Node `*.test.cjs`、联机中继合成测试。[检查脚本](#全量检查)的 `checks` 与 `desktop` 覆盖本级除 wasm32 clippy 以外的项目 | 依赖已编译时约 `1–2 分钟`，其中[回滚状态用例](#联机回归)占半分钟，`< 600 MiB` 内存，首次安装纯 Rust/Python/Node 依赖联网，零人工 |
| L2 跨端产物构建校验 | Wasm ABI、加载器、渲染/音频后端、构建编排脚本 | `python tools/build_engine.py --release --qa --desktop-check`，验证 Wasm 导入导出、产物同步以及原生与 Wasm 的黄金哈希一致。对应[检查脚本](#全量检查)的 `wasm`，同时补上 wasm32 clippy | 依赖已编译时约 `20 秒`（冷启动约 1–1.5 分钟），`< 700 MiB` 内存，首次安装 `wasm32-unknown-unknown` 约 30 MiB，零人工 |
| L2.5 本地全资产与战斗矩阵 | 玩法、AI、关卡、数据解析或联机协议改动 | [真实资源测试](#真实资源测试)、无头招式、闯关、视觉抽样与四协议联机回归，按改动抽查相关的版本与角色 | 真实资源测试在空闲的 8 核 16 线程机器上编译约 2 分钟、运行约 20 秒，单局招式或闯关数秒到数分钟；高 CPU，需本机 `dist/`，低人工 |
| L3 `ego-browser` 与真机联调 | 版本切换、实际资源、输入、音频、渲染、场景 | 启动本地服务并使用 `ego-browser` 实测完整交互路径 | `8–15 分钟`，中内存，仅访问本机回环零外网下载，中人工观察与截图复核 |
| 全角色普查 | 判定、切帧、生成对象、关卡或角色数据的大范围改动，发布前 | [qa_sweep.py](gameplay-tests.md#一次跑完全部角色) 跑遍五版全部角色的招式与关卡，列出报错、停滞、残留和重放不一致的线索，需要人工对照数据判断。不检查声音和画面观感 | 五版全量在 8 核 16 线程上约 `7 分钟`，占满 CPU，可限定版本与角色。需本机 `dist/`，中人工 |
| 资源引用审计 | 数据解析、取图、背景绘制或打包脚本的改动 | [asset_audit](asset-audit.md) 不运行游戏，查五版数据里会画错或不显示的引用，分清是移植版的问题还是数据本身如此。错位一类只列候选，要看画面确认 | 依赖已编译时编译约 `30 秒`、五版审计约 `2 秒`，低 CPU，需本机 `dist/`，低人工 |
| 逐帧画面核对 | 渲染、贴图编号、数据解析、抓投与持械位置的改动，发布前 | [lf2-visual](gameplay-tests.md#逐帧画面核对) 用真实按键打出全部招式，把每一帧的绘制命令与原版公式逐条比较，并生成总览图。不检查背景、血条、声音和玩法是否正确 | 抽样几秒，五版全量在 8 核 16 线程上约 `15 分钟`，占满 CPU，内存最多约 `10 GiB`。需本机 `dist/`，自动部分零人工，看总览图为中人工 |
| 性能专项 | 渲染、解码、混音、模拟热点，编译配置 | 用[基准](../crates/lf2-bench/README.md)比较单个热点，用[压测工具](gameplay-tests.md#流畅度压测)找出整局里最慢的帧。只测快慢，不判断对错，不能代替上面各级 | 基准每个用例约 `0.2 秒`；压测抽样几十秒，全量计划在 8 个物理核上每种构建 `8–20 分钟`，占满 CPU。真实画面需本机 `dist/`，低人工 |

L1 与 L2 可以用[一个脚本](#全量检查)跑完。全量检查、全角色普查与压测适合放到[可选的远程执行机](#重负载放到另一台机器)。

## L0 与 L1

从仓库根目录运行。下面列出单条命令，便于只跑与改动有关的部分，全部运行时用[检查脚本](#全量检查)。首次安装见 [README](../README.md#安装)。快速测试需要 Python 3.12、Node.js 24 与 Rust 工具链，Rust 版本、组件和 Wasm 目标由 [rust-toolchain.toml](../rust-toolchain.toml) 固定，`rustup` 会按需安装。合成测试用的位图、合成 PE 二进制与数据索引全部在临时目录生成，不读取本地游戏资源。

```bash
git diff --cached --check
git ls-files --cached --ignored --exclude-standard
git check-ignore .worktree/probe resources/ dist/ target/ .env
cargo fmt --all -- --check
python -m compileall -q tools tests
python -m unittest discover -s tests -v
node --test tests/*.test.cjs
node --check web/lf2_loader.js
node --check web/assets.js
node --check web/share.js
node --check web/direct.js
node --check web/online.js
node --check web/gamepads.js
for script in relay/*.mjs tests/qa_*.cjs tools/*.cjs crates/*/*.cjs; do node --check "$script"; done
npm ci --prefix relay --ignore-scripts --no-audit --no-fund
npm test --prefix relay
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy -p lf2-wasm --target wasm32-unknown-unknown --locked -- -D warnings
cargo clippy -p lf2-wasm --target wasm32-unknown-unknown --features qa --locked -- -D warnings
cargo test --workspace --locked
```

第二条命令应无输出，第三条应列出所有探测路径（`target` 或 `dist` 是符号链接时 git 会报错，改用检查脚本的 `ignore` 步骤），`cargo fmt` 应零差异，三遍 `cargo clippy` 应零告警。两遍 wasm32 检查覆盖原生目标编译不到的 FFI 代码。规则集见根目录 [Cargo.toml](../Cargo.toml) 的 `[workspace.lints]`，测试代码的例外见 [clippy.toml](../clippy.toml)。只改光栅代码时，可先用 `cargo test -p lf2-render --test raster_reference --locked` 对照逐像素参考实现，再跑全部测试。修改工作流后可用 `actionlint .github/workflows/ci.yml` 检查语法和表达式。修改文档后检查页内锚点、相对链接和示例命令。

在 Linux 上编译 `lf2-desktop` 需先安装 ALSA 开发库，Ubuntu 的包名是 `libasound2-dev`。

Python 脚本读写文本、与子进程交换文本时都要显式指定 `encoding="utf-8"`，命令行入口先调用 [tools/console.py](../tools/console.py) 的 `use_utf8_output()`，避免在 Windows 旧代码页下输出中文时崩溃。设置 `PYTHONIOENCODING=cp1252` 后运行单元测试，可在任何系统上模拟这种控制台。

## L2

`wasm32-unknown-unknown` 目标由 `rust-toolchain.toml` 声明，未经 `rustup` 管理的环境需自行安装。可选安装 `wasm-opt`，然后执行以下命令：

```bash
python tools/build_engine.py --release --qa --desktop-check
cmp web/index.html dist/index.html
cmp web/app.webmanifest dist/app.webmanifest
cmp web/assets.js dist/assets.js
cmp web/share.js dist/share.js
cmp web/direct.js dist/direct.js
cmp web/online.js dist/online.js
cmp web/gamepads.js dist/gamepads.js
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
node tools/qa_golden.cjs
```

核对退出码、五个 `dist/` 产物、`target/qa/` 垫片以及 Wasm 导入导出契约与 [web/lf2_loader.js](../web/lf2_loader.js) 一致。最后一条让 QA Wasm 跑与原生测试相同的合成场景，每组都应输出 `ok`，约 2 秒，不需要游戏资源。需要验证桌面可执行文件链接时将 `--desktop-check` 替换为 `--desktop`。

三种产物使用根目录 [Cargo.toml](../Cargo.toml) 中不同的编译配置，第三方依赖各编译一份，因此首次构建较慢：

| 产物 | 配置 | 取舍 |
| --- | --- | --- |
| `dist/lf2_kate.wasm` | `release` | 体积优先，只有光栅、解压和校验按速度优化 |
| `target/qa/qa.wasm` | `wasm-qa` | 与 `release` 相同，单独的输出目录让两版 Wasm 交替构建时不必重做 LTO |
| `target/desktop/` | `desktop` | 全部按速度优化，保留符号名 |

`PATH` 中没有 `wasm-opt` 时仍能构建，脚本会打印 `[WARN]`，此时的体积和速度都不是发布水平。CI 没有安装 `wasm-opt`，日志里的 Wasm 大小不能当作发布体积引用。[远程执行机](#在远程执行机上运行)也可能没装，在那里构建交付用的产物时，先把 Binaryen 的 `wasm-opt` 带过去并放进 `PATH`，构建后确认日志里写着「已执行 wasm-opt」。

改动 `lf2-golden` 或 `lf2-testkit` 后，可单独确认两者能编译到 wasm32。上文带 `--features qa` 的 clippy 也会检查这一点。

```bash
cargo build -p lf2-golden -p lf2-testkit --target wasm32-unknown-unknown --locked
```

## 真实资源测试

需要游戏数据的 Rust 测试都标为 `#[ignore]`，CI 不会执行。改动数据解析、音画解码、脚本转译或模拟规则时，在备齐 `dist/` 的本机运行：

```bash
cargo test --workspace --release --locked -- --ignored
# 用检查脚本运行同一条命令，并声明 dist/ 应当存在
python tools/full_check.py assets --expect dist
```

`assets` 作业还会先构建 QA 引擎，[逐帧比较联机的两端](#联机回归)，不改写 `dist/`。

**通过不等于比较过**。缺少某类资源时，用例打印一行 `SKIPPED[资源]: 内容 (原因)`，然后照常通过。检查脚本会把这些内容单独列在摘要里，结论写成「没有失败，但有 N 处因缺少资源而跳过」。`--expect` 用逗号分隔列出应当存在的资源，缺少或不一致时算失败：

| 资源 | 内容 | 缺少时跳过的检查 |
| --- | --- | --- |
| `dist` | `dist/` 的 `cas/` 与 `manifests/`，数据文件要与录制黄金哈希时相同 | 目录不存在时跳过整个作业，某一版数据不同时跳过那一版的黄金哈希 |
| `bgm` | `dist/bgm/` 的背景音乐 | 真实 MP3 解码，资源审计里关卡音乐是否存在 |
| `oracle` | `LF2_ORACLE_DIR` 指向的外部对照 | 下面五项对照：关卡数据、招式，以及关卡的出场条目、进程和整帧 |

直接运行 `cargo test` 时，没有 `dist/` 的用例会失败并说明找不到目录。

外部对照目录存放由游戏数据导出的关卡 JSON，不能入库。本机有这份目录时，再逐字段核对五版 `stage.dat`：

```bash
LF2_ORACLE_DIR=/绝对路径/对照目录 cargo test -p lf2-data --release --locked --test dist_parity -- --ignored
```

同一目录下的 `original-parity/` 存放原版战斗循环的逐帧记录，用来核对招式，以及关卡的出场、进程和整帧同原版一致的程度有没有退步。记录的生成方法和可信范围见[与原版逐帧对拍](original-parity.md)。

```bash
LF2_ORACLE_DIR=/绝对路径/对照目录 cargo test -p lf2-gameplay --release --locked --example original_parity -- --ignored
```

| 环境变量 | 含义 | 未设置 | 已设置但无效 |
| --- | --- | --- | --- |
| `LF2_DIST_DIR` | `dist/` 的绝对路径，其中要有 `cas/` 与 `manifests/` | 从所在 crate 逐级向上查找，在 `.worktree/` 中也能找到主工作区的 `dist/` | 测试失败，不会改用其他目录 |
| `LF2_ORACLE_DIR` | 外部对照目录的绝对路径 | 打印 `SKIPPED[oracle]: …` 并跳过这五项对照，其余检查照常 | 缺少所需文件时测试失败 |

空值视为未设置。cargo 在各 crate 目录里运行测试，相对路径会指向错误的位置。`tools/stress_wasm.cjs` 不会向上查找，在 worktree 中使用时要设置 `LF2_DIST_DIR`。

### 合并前跑原版对拍

PR 改动 `lf2-gameplay`、`lf2-core`、`lf2-data`、`lf2-lua` 或游戏数据时，作者合并前要在有原版记录的机器上运行上面的 `original_parity` 命令，把五个用例的结果写进正文。

全量检查代替不了它。执行机没有设置 `LF2_ORACLE_DIR`，这些对照每次都会跳过，摘要仍然是「没有失败」，只在跳过的几处里列出它们。

- 五个用例都要通过，运行约 10 秒，编译另算。原版记录有几 GB，不能入库，向维护执行机的人索取位置。
- 与原版一致的场景变少时，先当作退步来查。确实是有意的例外，就在同一个 PR 里调低 [main.rs](../crates/lf2-gameplay/examples/original_parity/main.rs) 里的下限，并在[有意保留的例外](original-parity.md#有意保留的例外)写明少了哪些场景。场景变多时调高下限。
- 改了游戏数据或数据解析时，先从 `export` 起[重新生成记录](original-parity.md#防止退步的用例)，再比较。改了 `build.py` 或 `run.cjs`，或者记录早于 PR 153，也要先重新生成。
- 自己跑不了时，请有记录的人对准备合并的提交跑一遍，有结果再合并。
- 五项对照里，`dist_parity` 的关卡数据一项目前跑不了：对照用的 JSON 由已移除的 C++ 引擎导出，现在找不到。改动 `stage.dat` 的解析时，在正文写明这一项没有比较过。

[PR 123](https://github.com/occcat/lf2-web/pull/123) 就漏了这一步。它增加了一条有意的例外，使 ver1、ver2、ver3 各少了 8 个一致的场景，却没有调低下限。核对场景数的用例从那时起在 `main` 上一直失败，全量检查只报告跳过，之后又合入了 4 个 PR，到做 [PR 137](https://github.com/occcat/lf2-web/pull/137) 时才发现。下限在 [PR 136](https://github.com/occcat/lf2-web/pull/136) 里补上。

### 量数据前先写明口径

普查和临时写的测量程序会给出「分身活多久」「多少局停住」这类数字。下结论之前先写清楚三件事，和数字放在一起：

- **数的是哪一刻**。写到能对上代码的程度，例如「体力第一次为 0 的那一拍」或「第一次进入第 12 或 14 类状态的那一拍」，不要只写「倒下」。体力清零不等于倒下：它不打断手上的动作，人物要打完这一招才倒地。
- **从哪里数到哪里**。录制提前结束时，没录到的部分不能算进去。
- **分母是什么**。是局数、施放次数还是对象数，有没有混进别的招式。

两个来源的数字对不上时，先对齐口径，再判断哪个对。口径不同的数字不要放在同一张表里比较，也不要据此改玩法。

[PR 136](https://github.com/occcat/lf2-web/pull/136) 有过这个教训。统计把体力清零当成了倒下，得出忍者版鸣人的分身出场 9 拍就倒，3425 个里只有 13 个冲得出去。于是加了一条规则让它们多留一会儿，黄金文件也跟着重做。改按倒地的那一拍量，出场到倒地的中位数是 57 拍，约三分之二会冲出去，与改动前相同。那条规则和黄金文件最后都撤回了。

### 重负载放到另一台机器

全量检查、全角色普查和流畅度压测会占满 CPU 几分钟到几十分钟。开发机同时在编译或跑其他任务时，压测的耗时不可信，编译也会被拖慢。手边有空闲的多核机器时，可把它当作可选的远程执行机：

- 按[普查的远程步骤](gameplay-tests.md#放到另一台机器上跑)克隆仓库、传送 `cas/` 与 `manifests/`，再运行同样的命令。逐帧结果与平台无关，发现的问题可以拿回本机重放。
- 全量检查见[在远程执行机上运行](#在远程执行机上运行)。
- 同一台机器一次只跑一项。压测期间不要编译，也不要跑普查。
- 检出和结果的位置、搬迁与清理见[任务资源放在哪里](#任务资源放在哪里)。
- 没有这样的机器时，在本机用 `--editions`、`--characters` 和 `--stride` 抽样，并把 `--jobs` 或 `--threads` 调低。
- 机器地址、口令和含角色名称的完整输出都不提交，PR 中只写脱敏统计。

## L3

1. 按[资源说明](resources.md)准备本地数据。改动打包脚本时在独立输出目录验证重建，核对五份清单引用的文件大小、摘要和背景音乐路径。
2. 运行 `python tools/server.py`，用 `ego-browser` 打开 [本地首页](http://127.0.0.1:18765/)。端口被占用时，把端口号作为第一个参数传给 `tools/server.py`，地址相应替换。记录浏览器、版本参数和初始状态。
3. 依次检查 `ver1`、`ver2`、`ver3`、`ntsd`、`vanilla`。每次等待顶栏标题切换至目标版本、画面上方显示“标题画面”，在调试面板的“资源”一行看到角色和地图数，检查页面是否停留在资源挂载错误。
4. 从原版进入第一关，确认状态栏显示战斗中和 `Lion Forest`，开场出现 `STAGE 1-1` 横幅。清空敌人后不动，确认右侧箭头闪烁、人留在原地。走出右边后黑幕合上再打开，进入 1-2，横幅换成新的编号。涉及输入时另测键位与焦点。涉及[画面](#画面)或[声音](#声音)时执行对应小节。未实测的路径要明确注明。
5. 涉及变身渲染时，分别直接选择觉醒凯特和从普通凯特变身，等出场闪烁结束后向左、向右各用一次防、前、攻。检查集气时角色、光圈和进度条，确认释放后仍可正常移动。
6. 涉及功能键时，按 [功能键表](../README.md#游戏功能键) 逐项对照按钮与组合键，确认 F1 暂停同步配乐，F2 推进后仍暂停，F7 恢复时配乐不断。带电脑队友闯关时按 F7，只有真人恢复。按 F4 后，对战和闯关应到对局选项，混战到布阵页，淘汰赛和演示到模式选择。先验证 F6–F9，再确认 F3 锁定和新一局重置。用全新页面从菜单进入普通闯关，检查解锁前后、清敌确认、搜索框焦点、全屏和窄屏布局。
7. 涉及选人、开战流程或结算时，从标题画面用按键走一遍下面几种，或跑[逐场景截图](#逐场景截图)的 `matches`、`championships`、`others` 并看总览图：
   - 对战：选人物、队伍、电脑人数和电脑的人物，在对局选项里换场地、难度、开局血量和音乐。打完在结算榜上依次试跳跃键（原地复活）、防御键（新开一局）和攻击键（离开）。打完回到对局选项，人物保留。
   - 混战：布阵后士兵上场，倒下的由后备补上。打完回到布阵页，阵型保留，再开一局。
   - 淘汰赛：每场打完回到对阵表，用自己的键位一直打到冠军画面。
   - 演示：一局结束后自动接下一局，按攻击、跳跃或 F4 回到模式选择。
   - 凯特隐藏模式 II 的 4-2 音乐盒：等待不会离开，解锁并按 F9 后才能走出去。
8. 关闭测试页和服务，只在 PR 中记录必要的脱敏证据。

下面的命令都在页面控制台执行。改动加载器、渲染或音频接口时，另把新旧加载器与新旧 Wasm 交叉各开一次，页面都应能进入对战并发声，画面或声音的路径可以降低，不能报错。

### 画面

三条路径的画面内容应完全相同，选择规则、降级原因与诊断字段见[渲染路径](rendering.md)。

| 路径 | 网页怎么切换 | 桌面端怎么切换 |
| --- | --- | --- |
| `gpu-compose`，GPU 绘制并放大 | 默认，或 `?render=auto` | 默认，或 `--render auto`，启动日志为 `drawing=GPU` |
| `gpu-scale`，CPU 绘制、GPU 放大 | `?render=scale` | `--render cpu`，启动日志为 `drawing=CPU (--render cpu)` |
| `canvas2d`，CPU 绘制、浏览器放大 | `?render=cpu`，或关闭“GPU 渲染” | 没有这一级 |

1. 用三种地址各开一局，`Module.renderStatus().path` 应与上表一致。没有真实显卡的机器默认就是 `canvas2d`。
2. 在 `gpu-compose` 下对战，反复调用 `Module.countWrongPixels()`，每次都应为 `0`。`null` 表示当前画面不是 GPU 画的，不能算通过。
3. 制造上下文丢失。执行 `loseContext()` 后应立即改用 `canvas2d`，对局不中断。执行 `restoreContext()` 后先回到 `gpu-scale`，随即升回 `gpu-compose`。第三次丢失后停在 `canvas2d`，把“GPU 渲染”关掉再打开才会重新启用。

   ```js
   lose = document.querySelector('canvas[aria-hidden="true"]').getContext('webgl2').getExtension('WEBGL_lose_context');
   lose.loseContext();
   lose.restoreContext(); // 等一秒再执行
   ```

4. “高刷补帧”默认打开，对局中的重绘次数等于屏幕刷新率。关掉后每秒最多重绘 30 次左右，对局速度、判定和操作不变。下面这行打印一秒内的重绘次数：

   ```js
   n = Module._lf2_frame_serial(); setTimeout(() => console.log(Module._lf2_frame_serial() - n), 1000);
   ```

   桌面端开窗口时默认补帧，单机、回滚和锁步都一样。在 **Control Settings** 里把 `Smooth motion (補幀)` 换成 `Off (關)` 就关掉，重新打开后仍是关的。带着 `--no-interpolate` 或 `--interpolate` 启动时只有这一次听它的，不改存下的选择。在 macOS 上，系统能把每张画面的间隔写进日志，不用改程序。先[装成应用](../README.md#4-装成-mac-应用可选)，再开一局：

   ```bash
   open -n --stderr ~/Desktop/hud.log --env MTL_HUD_ENABLED=1 --env MTL_HUD_LOG_ENABLED=1 ~/Applications/"LF2 Kate.app"
   ```

   每行 `metal-HUD:` 后面是帧号和两个内存大小，接着成对写着间隔和 GPU 用时，单位毫秒。每秒张数用行首的时间算，不要数行里有几对。量的时候窗口要露在外面，被完全遮住时不画。一定要用 `open` 启动：由远程工具直接启动的程序，约 12 秒后会被系统放慢，不补帧时掉到每秒 8 张。

5. “消除地面色块”默认打开。在 `Lion Forest`、`Stanley Prison`、`The Great Wall` 和 `Queen's Island` 按 F1 暂停后切换开关，前后画面应相同，地面与相邻贴图之间没有界线。开关只影响自制地图。
6. 刷新页面，三个开关都应保持刷新前的状态。

#### 逐场景截图

`tools/page_shots.cjs` 用真实的 Chrome 打开构建好的网页，用鼠标和键盘走到各个场景，截图并自动核对。工具会先关掉“高刷补帧”，让每张图都是完整的逻辑帧，只有 `smooth` 和 `paths` 自己打开它。改动菜单、背景、网页布局、加载器或渲染时，跑相关的几组代替手工点击：

```bash
node tools/page_shots.cjs menus,options --out target/shots
node tools/page_shots.cjs backgrounds --out target/shots --editions ver1 --only 2,10
```

| 组 | 内容 |
| --- | --- |
| `boot` | 首次打开、慢速网络、对局停下来等文件（断网时一直等，按 F4 能退出，恢复后开打）、再次打开时不重新下载、切换版本（各组都会核对引擎载入的版本与页面显示的一致），以及清单、资源、引擎缺失和断网时的提示，出错原因不能被其余下载的进度盖掉 |
| `menus`、`options` | 主菜单、模式选择、控制设置、录像信息，每个键位和按钮各点一次，保存的键位在重新打开页面后仍然有效 |
| `players`、`modes` | 选人、每名角色的头像、人数与对局选项、闯关选项、淘汰赛直到冠军、混战布阵 |
| `backgrounds` | 全部背景的两端、中间、前景角落和动画阶段，与按数据文件独立合成的参照逐像素比较 |
| `layout`、`panels`、`controls` | 桌面到手机的窗口尺寸、真实像素比、各个面板、快速开始、功能键和三套键位 |
| `paths`、`accidents` | 三条渲染路径互相比较，开关来回切换、显卡重置、切换标签页和改变窗口大小 |
| `gamepad` | 用假手柄从标题走到对局、暂停和退出，给 1P 选手柄之后页面上的键位，联机时用 Back 打开和关上房间面板，回滚和锁步各一局，自动在本机启动一个联机服务 |
| `online` | 联机窗口、从一人到满员的房间、没下载完就点准备、版本不同、断线，自动在本机启动一个联机服务 |
| `netplay` | 连接慢时在准备区紧接着改两次，联机对局的结算、掉线后恢复、中途退出，两端各自控制自己的角色，对局停在同一帧时比较两端的画面。这些都用锁步。另有一局回滚，客人掉线时两端都留在对局里，连回来以后打到出结果 |
| `fights` | 每名角色的头像与血条，2 至 8 人的对局和结算榜，对局中的全部功能键 |
| `seats` | 每个人的按键只控制自己选的角色：对战、重赛、闯关、混战各一到四人，淘汰赛的左右两侧与晋级之后，快速开始的每个按钮。晋级之后需要 `--qa` |
| `matches` | 从标题画面用按键一直打到结算之后：对战赢与输、四人对战、四人闯关、生存、混战。检查按键归属、队伍、场上兵力，以及离开结算榜后到哪一页。用 `--qa` 时才保证赢得了「对战赢」 |
| `championships` | 整届淘汰赛，单打双打各抽签七次：第一席在哪一侧、血量带到下一场、输掉以后由电脑打完、两名真人。需要 `--qa`，把对手的血量调低 |
| `changes`、`smooth` | 变身之后的头像与血条，高刷补帧时两个逻辑帧之间的位置 |
| `items` | 每件武器在空中、手里、飞行和落地时的样子，需要 `--qa` |
| `stages` | 每一关每一小关的开场、过关箭头、换章和谢幕，需要 `--qa` |
| `others` | 生存各波、闯关失败、演示、淘汰赛、混战、两间点唱机房间，生存需要 `--qa` |

- 需要有独立显卡或核显的机器，没有真实显卡时会报「GPU 没有画这个画面」。`online` 和 `gamepad` 还需要先安装 `relay` 的依赖。Chrome 不在默认位置时用环境变量 `CHROME_PATH` 指定。
- 本机 `dist/` 要有网页构建产物。游戏资源不在同一个目录时用 `--assets` 指定。
- 第一行输出写明网页和引擎是从哪个提交构建的、在不在 `main` 上，`<组>.run.json` 里也有一份，报告问题时照抄。依据是 `tools/build_engine.py` 构建时写的 `target/builds.json`；构建之后切换过提交不影响，产物被换过就显示 `an unknown commit`。文件里的 `loaded` 是引擎实际载入过的版本。
- 随机角色、随机地图和菜单壁纸由种子决定，默认 `--seed 1`。种子相同时出场的角色和地图相同，对局里每张截图停在哪一帧仍可能差几帧。
- 每组每个版本约 `20–80 秒`，`seats`、`matches`、`championships` 约 `2–4 分钟`，`stages` 每个版本数分钟。默认五个版本同时跑，占用约 5 个核心和较多显存。
- `--qa target/qa/qa.wasm` 用 QA 版引擎代替正式引擎，因为只有它能直接进入某一关、由电脑代打。`stages` 可以用 `--only 0,1,2` 指定关卡编号。
- `matches` 和 `championships` 由脚本代替玩家打，只发键盘事件，打不赢很正常：闯关里四人全部倒下也算走完。它们检查流程和按键，不能证明某一关打得过。
- 输出目录里，每张截图一个 PNG，`<组>-<版本>-<序号>.jpg` 是带说明的总览图，有问题的截图带红框，`<组>.json` 是全部结论。发现的问题逐条打印，命令始终返回成功。**自动判定查不出难看或放错位置，总览图必须人工看过。**
- 截图来自游戏资源，只能放在 `target/`，不得提交。

对局中的截图按数据文件另行切出每个对象的贴图，再到画面里找。应该在的位置只剩背景，或者附近没有别的对象却画着别的东西，就算有问题；被别的对象挡住的不判断，截图说明里的 `hidden` 是它们的数量。角色每一招的逐帧核对不在这里。

判定规则在 [page_checks.cjs](../tools/page_checks.cjs) 和 [page_objects.cjs](../tools/page_objects.cjs)，单元测试是 `node --test tests/page_*.test.cjs`。

### 资源缓存

改动 [web/assets.js](../web/assets.js)、加载流程、`tools/server.py` 或资源打包格式时检查，规则见[资源加载](loading.md)。[逐场景截图](#逐场景截图)的 `boot` 组会自动做前两步。

1. 用全新的浏览器配置打开页面，等调试面板“加载”一行显示“已到齐”，“缓存”一行的已存大小不再增加。
2. 刷新页面，“已到齐”后执行下面这行，应为 `0`。“缓存”一行应为“下载 0”。

   ```js
   performance.getEntriesByType('resource').filter(r => r.name.includes('/cas/') && r.transferSize).length
   ```

3. 依次切换五个版本，每个都等到“已到齐”再刷新，每个版本都不再下载。重新打包后打开一次，只下载内容变了的文件，已存大小不会越积越多。
4. 点“清空资源缓存”，已存变成 0 MB，当前一局不中断。刷新后重新下载，键位和音量不变。
5. 禁用 IndexedDB 再打开（在控制台之外注入 `Object.defineProperty(window, 'indexedDB', {value: undefined})`，或用浏览器的隐私设置阻止网站保存数据），游戏照常加载，“缓存”一行写明浏览器不允许保存。
6. 用[跨源模拟](loading.md#在本机模拟)各开一次：不带参数，加 `--redirect`，加 `--min-size 0 --expire 0.5`。三种都应能进入标题画面，头像和配乐正常，刷新后“缓存”一行为“下载 0”。跨源请求的 `transferSize` 总是 0，不能用第 2 步的命令判断。
7. 用 `curl -I` 核对[响应头](loading.md#程序文件)，带上 `If-None-Match` 再请求一次应返回 304，重新构建后返回 200。

### 慢速网络

改动[加载顺序](loading.md#加载顺序)、并发数或请求方式时测量，约 `5 分钟`，全程在本机。用两种布局各开一个服务器，比较改动前后的数字：

```bash
python tools/storage_server.py 18780 --min-size inf --rate 2 --delay 100
```

```bash
python tools/storage_server.py 18782 --rate 2 --delay 30 --storage-delay 100
```

第一种全部来自网站自己，第二种把不小于 64 KB 的文件放到另一个来源。要比较改动前的网页，在另一个目录放一份旧的 `index.html` 和 `*.js`。

1. 每次测量前清空这个地址的 IndexedDB 和浏览器缓存，加 `?seed=1` 打开。
2. 记下 `isReady()` 变成 `true` 的时间，这是**到标题**。立刻点第一个快速开始，状态的 `scene` 第一次变成 4 的时间，是**到开打**，这时角色、敌人和场地应当齐全。再等 `here.files` 等于 `total.files`，是**全部到齐**。
3. 选人时移动光标，光标所在角色的文件应先到。查 `Module.battleAssets([id], -1, -1, 0)` 列出的文件在 `Module.FS` 里是否都已存在。
4. 后台下载时断网几秒再恢复，应只提示一次，之后自动补齐，不影响操作。

改动[对局等文件](loading.md#对局等文件)、[联机房间](loading.md#联机房间)或失败处理时，把 `--rate` 降到 `0.5`，再检查下面几项，约 `15 分钟`：

1. 对战选随机角色，再各开一局闯关、混战、淘汰赛和演示。都应先停在加载画面，`waitingForFiles` 为 `true`，到齐才开打。开场约 2.5 秒内角色本来就会闪烁，截图要晚于这个时间。
2. 停在加载画面时按 F4 和 Esc，各应回到上一页，之后能正常再开一局。
3. 停在加载画面时用开发者工具断网 10 秒以上，应提示“对局需要的文件下载失败”并一直等，恢复后几秒内开打。
4. 用开发者工具拦下参战角色的一张图（`Network.setBlockedURLs`），约 12 秒后应缺着这张图开打，放行后自动出现。让清单指向一个不存在的文件，应几乎不等。
5. 闯关开打后断网，解锁功能键后用 F9 清场，走到下一小关，应停在幕间，恢复后继续。
6. 另开一个中继和两个不同端口的页面，只给客人限速。客人点准备后显示进度，到齐才变成已准备。房主随后换角色，客人应自动撤回，补齐后再自动准备。对局中清空客人的 IndexedDB 再刷新，应写着还差几个文件，补齐后继续。
7. 用 `requestAnimationFrame` 记录边打边收文件时每帧的间隔，与全部到齐后比较，不应有超过 50 毫秒的帧。

2026 年 12 月在一台 Mac 上测得的结果，单位秒，资源已压缩，带宽 2 MB/s，“以前”是全部到齐才能操作。每格测两次，相差不超过 0.2 秒：

| 版本 | 布局 | 到标题：以前 | 到标题 | 到开打：以前 | 到开打 | 全部到齐 |
| --- | --- | --- | --- | --- | --- | --- |
| 凯特原版 | 同一来源 | 21.8 | 8.7 | 22.2 | 12.7 | 22.4 |
| 凯特原版 | 两个来源 | 14.0 | 4.9 | 14.4 | 7.4 | 15.2 |
| 凯特原版 | 同一来源，HTTP/2 | 14.7 | 4.3 | 15.1 | 6.9 | 16.3 |
| 忍者版 | 同一来源 | 31.7 | 13.6 | 32.3 | 18.0 | 33.0 |
| 忍者版 | 两个来源 | 19.2 | 8.1 | 19.8 | 10.8 | 20.2 |
| 忍者版 | 同一来源，HTTP/2 | 20.6 | 7.6 | 21.2 | 10.3 | 24.7 |
| 官方原版 | 同一来源 | 17.2 | 7.5 | 17.4 | 8.3 | 17.7 |
| 官方原版 | 两个来源 | 9.7 | 4.4 | 9.9 | 4.8 | 10.7 |
| 官方原版 | 同一来源，HTTP/2 | 10.4 | 4.0 | 10.6 | 4.5 | 13.5 |

这两个服务器只支持 HTTP/1.1。HTTP/2 的三行用临时写的服务器测得，延迟同为 100 毫秒。同一来源时，时间主要花在 6 个连接轮流等延迟上，部署时用支持 HTTP/2 的服务器或 CDN，到标题的时间还能再少四到五成。

### 随机结果

引擎自己不读时间。没人给它种子时，用原版内置的随机数表，每次运行都一样，单元测试、黄金场景、普查和压测都靠这一点。玩家打开的网页和桌面窗口在启动时各给一个新种子，要重现某次结果就自己指定：

| 入口 | 指定种子 | 不指定时 |
| --- | --- | --- |
| 网页 | 网址加 `seed=7`，例如 `?ed=ver1&seed=7` | 每次打开都不同 |
| 桌面端 | `--seed 7` | 每次启动都不同，`--headless` 和 `--test` 用内置的表 |
| 直接驱动引擎的代码 | `Lf2App::set_random_seed(7)` | 内置的表 |

和原版一样，每次选「Game Start」都会接着同一个序列换一张新表。联机对局只用房间或房主给的种子，与这里无关。新写的脚本打开网页时要带上 `seed`，否则演示、随机选人和随机地图每次都不同。

### 声音

| 路径 | 混音位置 | 怎么切换 |
| --- | --- | --- |
| `worklet-wasm` | 音频线程 | 默认 |
| `worklet-ring` | 主线程，经环形缓冲送出 | `?audio=ring` |
| `script-processor` | 主线程 | `?audio=script` |

1. 打开页面并点击画布，控制台应显示 `[LF2 audio] worklet-wasm`。出现其他路径时，括号内是退回的原因。
2. 做[主线程阻塞试验](#主线程阻塞试验)。
3. 用两个地址参数各开一次，确认有声音，音量归零后电平为 0，调回后恢复。
4. 在 `ver1` 点击“森林第一关”，配乐响起后按 F1，`__lf2KateWeb.getAudioDiagnostics().sdlLiveRms` 应降为 0，再按一次后从原处续播。
5. 播放配乐时切换到其他版本。新版本载入后旧声音应立即停止，不与新配乐重叠。
6. 检查试音、电平表、静音和输出设备切换。

#### 主线程阻塞试验

在音频线程内录音，同时让主线程忙等 500 毫秒。被测声音必须持续且不衰减，会自然减弱的音效分不清是断音还是播完。凯特版的关卡配乐符合要求，试音音效只用来测出声时间。

```js
async function stallTest(ms = 500, midway = () => {}) {
  const ctx = Module.audioContext, sleep = t => new Promise(r => setTimeout(r, t));
  const code = `registerProcessor('tap', class extends AudioWorkletProcessor {
    constructor() { super(); this.peaks = []; this.port.onmessage = () => this.port.postMessage(this.peaks); }
    process([input]) { this.peaks.push(Math.max(0, ...(input[0] || []).map(Math.abs))); return true; }
  })`;
  if (!ctx.tapReady) await ctx.audioWorklet.addModule(URL.createObjectURL(new Blob([code], { type: 'text/javascript' })));
  ctx.tapReady = true;
  const tap = new AudioWorkletNode(ctx, 'tap', { numberOfOutputs: 0 });
  ctx.__lf2Analyser.connect(tap);
  await sleep(500);
  const start = performance.now();
  while (performance.now() < start + ms / 2);
  midway();
  while (performance.now() < start + ms);
  await sleep(500);
  const peaks = await new Promise(done => { tap.port.onmessage = e => done(e.data); tap.port.postMessage(0); });
  ctx.__lf2Analyser.disconnect(tap);
  const toMs = blocks => Math.round(blocks * 128000 / ctx.sampleRate);
  let quiet = 0, longest = 0;
  for (const p of peaks) longest = Math.max(longest, quiet = p < 1e-4 ? quiet + 1 : 0);
  return { path: Module.audioStatus().path, silentMs: toMs(longest), firstSoundMs: toMs(peaks.findIndex(p => p >= 1e-4)) };
}
```

1. 在 `ver1` 点击“森林第一关”，等配乐响起后执行 `await stallTest()`。`silentMs` 是最长的静音，应为 `0`。
2. 刷新后停在标题画面，执行 `await stallTest(500, Module._lf2_web_test_sound)`，它在阻塞到一半时触发试音。`firstSoundMs` 应约为 `750`，即触发后立刻出声。同时听恢复后有没有积压的声音集中爆发。
3. 用 `?audio=ring` 重复两步作对照，确认试验本身能发现断音。`silentMs` 应超过 `300`，`firstSoundMs` 应在 `1000` 以上。`script-processor` 阻塞时会重复播放旧缓冲，`silentMs` 没有意义，只看 `firstSoundMs`。

重负载会让主线程和音频线程都变慢。记录系统的 1 分钟平均负载，比较两个构建时在同一台机器上交替各测几次。

## 本地战斗回归

大批量改动判定、变身、招式表或闯关时，参考[战斗回归步骤](gameplay-tests.md)追加沙包与闯关验证。先按版本抽查，再并行跑完整矩阵，留出数分钟至数十分钟 CPU 时间。无头引擎不检查画面与声音，保留上面的浏览器检查。

改动选人、开战流程，或按槽位区分真人与电脑的代码时，先跑下面的用例，数秒完成，不需要游戏资源：

```bash
cargo test -p lf2-app --locked --test character_selection --test match_start
```

`character_selection` 从标题界面按键走完选人：选人物和队伍、倒数、电脑人数、逐个给电脑选、对局选项，以及每一步的返回。它还检查对局至少有两方，不会一开始就结算。

`match_start` 从菜单或联机房间走到开战，固定每名角色的槽位、`owner`、队伍、头顶标签和结算表标签。另从开战走到结算，确认四名键盘玩家不论是否参战都能关闭结算榜，电脑不能，演示局会自动接下一局。槽位规则与原版相同：第 N 席的真人在 N 号槽位，电脑在 N+10 号，照抄原版的判断才成立。黄金场景不经过开战流程，发现不了开战时的分配错误。注释里以 `Original:` 开头的是移植版与原版仍不相同的地方。

### 手柄和触屏

改动键位、装置、摇杆、触屏布局或控制设定时，先跑下面的用例，数秒完成，不需要游戏资源，也不需要手柄：

```bash
cargo test -p lf2-app --locked --lib devices
cargo test -p lf2-app --locked --lib touch
cargo test -p lf2-app --locked --lib net_
cargo test -p lf2-app --locked --test devices --test options_mouse
cargo test -p lf2-app --locked --test room_rollback a_gamepad
cargo test -p lf2-app --locked --test room_rollback every_device
cargo test -p lf2-app --locked --test room_rollback letting_go
cargo test -p lf2-desktop --locked gamepads
cargo test -p lf2-desktop --locked touch
cargo test -p lf2-desktop --locked overlay
node --test tests/gamepads.test.cjs
```

- `devices` 像外壳那样报告手柄和手指，由引擎的逐帧推进完成其余部分：手柄走完菜单、每个手柄各是一名玩家、推到底真的跑起来、Start 和 Back、拔掉时松开一切、在控制设定里选装置改键存盘再读回，以及越界编号、NaN 和多余手指不起作用。手指在房间里点错行再滑到对的行、横滑改值、用数字键填房间号。
- `touch` 检查 20:9、16:9、4:3 和竖着拿的屏幕，各配大中小三种键和左右互换：全部在屏幕里、互不重叠、画面尽量大。
- `room_rollback` 的 `a_gamepad…` 用键盘、手柄和触屏各打同一局，回滚和锁步下每一帧发出的输入和状态摘要都要相同。`every_device…` 检查联机时四个手柄、键盘和触屏都控制本机的人物，不管设定里怎么选。`letting_go…` 检查对局被面板盖住时：清输入后一直推着的摇杆和按着的手指都不再起作用，外壳再报告一次才重新生效。
- `gamepads` 是桌面端从系统到引擎的那一段：同一件事说两遍只算一次，窗口不在最前面时不听。
- `net_places` 检查房间页面上能点的东西：互不重叠、都在面板里，锁住的行点不动。点空白处什么都不做，等待时要点 `Cancel` 才取消。
- 桌面端的 `touch` 是按键和菜单的画法与操作：接上手柄或键盘后淡出，单机对局开菜单就暂停，手指、鼠标、键盘和手柄都能用菜单，点菜单外面没有反应，设置存盘，窗口被盖住时放开所有手指。`overlay` 把形状画到离屏的画面上核对像素，没有显卡时跳过。
- `gamepads.test.cjs` 是[网页](../web/gamepads.js)从浏览器到引擎的那一段：谁先用谁排前面，总停在一头的轴不算数，被面板盖住或切走时全部松开，回来后方向接着走、攻击要重按，以及拔掉和换一个。浏览器和引擎都是假的。[逐场景截图](#逐场景截图)的 `gamepad` 组在真实浏览器里塞一个假手柄，走菜单、对局、控制设定和联机房间。

**这些不经过真手柄。** `gilrs` 读系统手柄的那一小段只有按键对照表有用例。发布前最好接一个真手柄走一遍：插拔、菜单、对局、切到别的窗口再切回来。Windows 自带的输入注入接口（`InputInjector`）造出的手柄 `gilrs` 看不到，不能代替。Windows 只把手柄的输入给最前面的窗口，先确认那是游戏。Android 模拟器可以造出系统认得的手柄，见下一节。

### Android 应用

全量检查编译不到只属于 Android 的代码。改动 `crates/lf2-android`、`android/`，或桌面端的窗口、显卡、声音、手柄时，在装了[编译工具](android.md#打包)的电脑上运行：

```bash
python tools/build_android.py --check
python tools/build_android.py --abis x86_64 arm64-v8a
```

再把两个安装包装进模拟器各走一遍：

1. 从安装开始，看解出文件的进度、选版本、标题画面，打完一局。第二次打开时不再解文件。
2. 对局中回到桌面再打开，重复四次以上，每次都从停住的地方接着打，离开时不占 CPU、没有声音。
3. 返回键：对局中先暂停再结束，菜单里退一步，标题画面切到后台。
4. 手柄：菜单、走、跑、三个键、Start，中途拔掉再插上。
5. 分别在有 Vulkan 和没有 Vulkan 时启动，后者给模拟器加上 `-feature -Vulkan`。日志里 `GPU initialized` 一行写着实际用的是哪个。

手柄用 `adb shell uinput -` 造。它从标准输入逐行读 JSON，先用 `register` 说明有哪些按键和摇杆，再用 `inject` 送出按下和松开，结束时手柄就拔掉了。系统把它当真手柄，不用改应用。模拟器代替不了真手机：声音的延迟、发热、厂商改过的系统和真手柄的按键排列都要在手机上看。

## 联机回归

- L1 在根目录执行 `npm ci --prefix relay --ignore-scripts --no-fund --no-audit`、`npm test --prefix relay` 和 `node --check web/online.js`。单机临时端口的四协议同房、桌面端与网页同房、重连、超时、不同步、乱序和模拟延迟测试只用合成命令，无需游戏数据，安装后约一秒。中继的发帧节拍、状态核对、延迟上报和自动输入缓冲用假时钟测试，结果与机器快慢无关：

  | 用例检查的内容 | 判据 |
  | --- | --- |
  | 长期节拍 | 定时器间隔不超过 6 毫秒时，1200 帧平均 33 毫秒，误差小于 0.1 |
  | 停顿之后 | 相邻两帧至少隔 27 毫秒，不连发；最后一份输入到达时当场发帧 |
  | 状态核对 | 核对期间帧间隔不变，两次重叠才停；不一致时报出核对的那一帧；与结算、重连交错时不会卡住 |
  | 延迟与缓冲 | 非法的 `rtt` 不生效，数值跟着席位走；各种延迟换算出的帧数；无人上报时不变 |

  真实网络下的手感和真实定时器的抖动不在其中。
- 改动联机开局、回滚联机或模拟状态时，先跑下面三条。都不需要游戏资源，也不读时钟，`rollback_state` 约需半分钟，其余数秒内完成。

  ```bash
  cargo test -p lf2-net -p lf2-app --locked
  cargo test -p lf2-gameplay --locked --test engine_fingerprint
  cargo test -p lf2-golden --locked --test rollback_events --test rollback_state
  ```

  | 用例 | 覆盖内容 |
  | --- | --- |
  | `lf2-net` 的 `network_outage` | 输入窗口。断网、延迟尖峰、单向延迟、丢包和乱序后不失步，无法恢复时明确报告 |
  | `lf2-golden` 的 `rollback_events` | 事件去重。音效、配乐切换和返回菜单不重不漏，与没有回滚过的同一局相同 |
  | `lf2-golden` 的 `rollback_state` | 快照等价。每 8 帧做一次最深回滚后状态逐字段相同，不进状态哈希的内容不影响战局 |
  | `lf2-gameplay` 的 `engine_fingerprint` | 引擎指纹。同一份源码算两次相同，换行符和文件顺序不影响，只含决定战局的四个 crate |
  | `lf2-app` 的 `room_rollback` | 房间里的回滚对局。2–4 人带电脑经有延迟、抖动、丢包和乱序的内存网络打完一局，每帧的哈希、结局的帧号和结果都与锁步相同。中断两秒后能补齐，三个人的确认互不影响，失步时报出帧号。三个版本的角色混在一起时也是如此。另含结算规则、等通知再开始、清空按键、来源不符的数据报和装了 Lua 模组的情形。加 `-- --ignored` 用真实数据让火影版和凯特版互为主客，客方每个角色都上场并放招式，release 构建约 3 秒 |
  | `lf2-app` 的 `rollback_integration` | 八席。八个实例互联，每席只听自己的按键，标签与席位对应，另含等待和失步提示 |
  | `lf2-app` 的 `lockstep` | 锁步联机。两端先各自玩过不同内容，再打同一局对战、闯关和生存，每帧的完整状态哈希相同。排队播放的一端与到达就推进的一端也相同，出结果后不再播放。加 `-- --ignored` 用真实数据让火影版和凯特版互为主客，客方每个角色都闯一段关 |
  | `lf2-app` 的 `playout` | 帧的播放时刻。均匀、抖动、一次到达很多帧、延迟变小和中途切换时，等待不超过 66 毫秒，不漏帧也不提前。时间由用例给定，与机器快慢无关 |

- 改动桌面端的房间联机、联机大厅的房间画面或兼容摘要时，跑 `cargo test -p lf2-desktop --locked --lib room` 和 `cargo test -p lf2-app --locked --lib net_lobby`，数秒完成，不需要游戏资源，也不需要中继。

  | 用例 | 覆盖内容 |
  | --- | --- |
  | `lf2-desktop` 的 `room` | 房间客户端。用假的线路逐条喂中继的消息：入座、选角与连续改动、房主改规则、按帧推进与每 60 帧提交摘要、断线重连补帧、两次 Esc 退出、被拒绝时的提示。均匀播放时按键照样在到达时发送，出结果后不再发送，旧中继和无人值守时不排队，各人的延迟，自动输入缓冲。回滚对局另有：退回锁步的各种条件和画面上的原因，两台桌面端互相转发数据报打完一局，数据报分条，结果和失步各报一次。掉线时照常推进，重连后接着打，并补发最后的结论；离开期间已经结束的，回来显示结果；两秒没有音讯就先不发数据报；提示里写明谁掉线。直连：两台经本机的 UDP 真的连上，数据报两条路都走，中继断开后只靠直连也接着打，两边逐帧相同，对方的状态栏里写着走哪条路；有人回来时立刻重新呼叫；有一方不支持或关掉时不呼叫。旧中继上掉线、没有收到结束通知时回到房间。缺文件时：什么情况不入座和各自的说明，确认、进度、失败后再试，掉线不中断，房主换客方，数据不同只试一次。这一局要用的文件没到齐不算准备好，到齐后自动准备，又缺时撤回，对局中只取不换。自己是房主时：换客方、先取再换、放弃、服务不答应时换回原来的 |
  | `lf2-desktop` 的 `room_host` | 从菜单按键和从命令行进房间，经本机 TCP 连到一个假中继。回滚对局每推进一帧就发出数据报，失去焦点时松开所有键。从假中继取齐一个版本和它的客方，载入后转而借给别人，再进房时不用取。图片和声音没到齐时照样载入和开打，到一个用一个 |
  | `lf2-desktop` 的 `room_link` | TCP 线路。逐行收发、默认端口、连不上和断开，离开时中继还在发东西也收得到最后一条 |
  | `lf2-desktop` 的 `direct` | 准备区直连。两端在同一个进程里经本机的 UDP 取齐一个版本，中继一次都不用。直连断了改向中继要。没有答应给的、格式不对的一律应答 0 字节，一次最多 1 MB 的算法与网页相同。`room_host` 里另有一条：信令经假中继转送，中继不给文件时也取得齐，开局后直连关掉 |
  | `lf2-desktop` 的 `borrow`、`lend`、`library`，`lf2-stream` 的 `relay` | 取和借。先后次序、每批的大小、换人、等待和放弃、坏内容不保存、本机有同一份内容时不取，没取齐的不借给别人。请求的格式用一个假的 HTTP 服务核对 |
  | `lf2-app` 的 `net_lobby` | 大厅里填中继地址和房间号，房间画面的光标与按键，只用鼠标也能走完 |

- 改动 `crates/lf2-direct` 或升级它用的 `str0m`、`dimpl` 时，跑 `cargo test -p lf2-direct --locked`，数秒完成，不需要资源、中继和浏览器。两端在同一个进程里经本机的 UDP 真的连上：对局的数据报双向收发，文件应答按序到齐，取消和挂断对方都知道，信令丢失后重新呼叫，逐处改坏的信令和网页发来的真实信令，以及线程里出错时只断开直连。准备区的请求和应答也在内：一问一答、新的请求停下旧的、太慢的人不再问、传到一半断开、坏的请求。它不证明能和浏览器连上，那要在同一个房间里实测。

- 改动网页的房间面板、延迟显示、播放、直连或重连时，跑 `node --test tests/online_room.test.cjs tests/direct.test.cjs tests/lf2_loader.test.cjs`，数秒完成。它用假的引擎、时钟和中继消息运行 `web/online.js`，覆盖均匀播放时的核对与输入、隐藏页面、旧中继、出结果之后、延迟显示不重画面板和自动输入缓冲。回滚对局另有：同步方式一行与退回锁步的原因、数据报的收发和分条、结果只报一次、失步和断线、后台时钟，以及两页经真实中继走完一局。掉线后接着打也用真实中继的房间逻辑：对局和直连不停、重连后补发没送到的结论、开打之前断线、回来时本局已经结束、等到超时、关闭页面，以及旧中继上仍然立即结束。假引擎只核对调用次序，不证明各端状态相同，那由 `qa-wasm.mjs --rollback` 检查。
- `relay/share.test.mjs` 把同一份 `share.js` 接到真的中继和 HTTP 上，检查三个网页先后进房、传到一半时给出方离开、有人给坏内容，以及退出再回来只取剩下的。
- `tests/share.test.cjs` 检查 [web/share.js](../web/share.js)：对方的清单逐项改错都不收，应答切成任意长短都能拆开，凑批和上限，急用的插到前面，给错的人不再问，断线、繁忙和没人能给各怎样处理，以及几个人经假中继接力传一个版本。数秒完成，不需要资源和引擎。它不证明引擎打得开真实的文件，也不测速度。
- `tests/direct.test.cjs` 用假的 `RTCPeerConnection` 检查 [web/direct.js](../web/direct.js)，对局的数据报和准备区的文件都在内：地址先于描述到达、长描述分片、信令丢失后重试、断开后重建、上一局的连接不留下任何消息，以及没有 WebRTC 的浏览器。它不证明真实的浏览器和网络能连上。改动这个文件后，在两个标签页里打一局回滚对局，面板在对方的席位上应显示“直连”，再用 `kill -STOP` 暂停中继十几秒（之后 `kill -CONT` 恢复），对局应当不停。直接结束中继进程会连房间一起丢掉，不能这样试。
- 新旧版本不能互相回滚联机。模拟规则或 `state_hash64` 的算法变了，引擎指纹随之改变，双方开局时就会得到[版本不同的提示](online.md#版本不同时)，不需要递增协议版本。验证时各端使用同一次构建。
- L2 按前文运行 `python tools/build_engine.py --release --qa`。实际玩法验证需本地资源，留出几分钟 CPU 和四个独立 Wasm 实例的内存。
- L3 按[联机指南](online.md)用 `ego-browser` 分别开 2–4 个页面，改动桌面端的房间联机时再让一个[桌面端窗口](online.md#桌面端加入房间)进同一个房间。检查双方输入、敌我血条、选角、地图、电脑补位、闯关、波次、结算和再开。对局期间刷新一个页面，核对其余页面暂停、恢复后帧号继续以及原席位仍能移动。离开后检查 `/healthz`。跨设备与真实公网延迟另记。
- 改动播放时机或同步方式时，按[量联机手感](#量联机手感)比较改动前后。
- 改动桌面端的主循环或系统相关的部分时，让一台有窗口的桌面端和另一台同房打回滚对局，把窗口隐藏或最小化至少两分钟，回来后结束这一局。期间另一台的画面应当一直流畅，结束帧除以对局的秒数约为 30。不要看日志里的 `stalledTicks`，它只是最后一帧等了几拍，不是整局累计。macOS 约一分钟后才开始放慢看不见的程序，只看半分钟会漏掉。
- 改动网页端的回滚联机时，用 `ego-browser` 开两个标签页，经 `RTCDataChannel` 接上 `Module.rollback` 打完一局。它没有界面，连接信息由测试脚本在两页之间转交。结束时两页 `stats()` 的最后一帧、`stateHash32` 要相同，`desync` 为 `false`。

- 改动回滚对局的开局、结算、数据报或 `Module.rollback` 时，跑 `node tests/qa_rollback.cjs`。它用 `web/lf2_loader.js` 和游戏数据开四个实例，四真人加两电脑经内存里的转发打到分出胜负，转发带延迟、抖动和 15% 的丢包。各端的结局要相同，再把同一串按键交给锁步，结束的帧、结果和每个角色的状态也要相同。除了五个版本，还有凯特版 3 和火影版互为主客的两局，名字写成 `ver3+ntsd` 和 `ntsd+ver3`。全部约一分钟，不需要中继，全量检查的 `assets` 作业包含这一项。
- 改动 `step_frame`、快照或网页引擎的编译选项后，用 `node tests/qa_rollback.cjs --bench vanilla ntsd` 量四真人加四电脑时一帧的耗时，分为不回滚、回滚 4 帧和回滚 8 帧。一帧是 33 毫秒，回滚 8 帧应在 12 毫秒以内。机器要空闲。

```bash
node tests/qa_online.cjs
node relay/qa-wasm.mjs
node relay/qa-wasm.mjs --long
node relay/qa-wasm.mjs --rollback
node relay/qa-desktop.mjs
```

第一项对每版四种配置各打 10000 帧，逐帧比较两端，另让一端把 600 个到达不均匀的帧排队播放，每帧的状态仍要相同，五个版本约 10 秒。全量检查的 `assets` 作业包含这一项，其余各项要手动运行。可以只跑一个版本并指定帧数，例如 `node tests/qa_online.cjs ntsd 2000`。第二项让真实 HTTP、WS、TCP 和 UDP 连接加入同一个房间，中途换新实例重放。第三项加速中继时钟，覆盖跨包重放与持续轮询。这些测试不测图像、声音或真实网络手感。

第四项打五局回滚对局，每版一局，两到四人，有的带电脑，打到分出胜负，每局约 30 秒，两局同时跑。可以只跑指定的版本，例如 `node relay/qa-wasm.mjs --rollback ntsd ver3`。一部分席位经过带延迟、抖动、丢包的[转发](#量联机手感)，其余直接走 HTTP、TCP 和 UDP。各端结局的帧号、状态摘要和结果要相同，途中不能失步。每局输出一行，`again` 是每人平均每帧重算几帧，`waited` 是停下等别人的次数，`messages` 是每人每秒发给中继的消息数，中继的上限是平均每秒 120 条。

第五项另外需要 `python tools/build_engine.py --release --qa --desktop` 构建的桌面端可执行文件。它让无窗口的桌面端和节点里的网页引擎经真实中继同房，五个版本各六局：

| 对局 | 房主 | 网页一侧的线路 | 打到哪里 |
| --- | --- | --- | --- |
| 锁步，三人。一台桌面端只有别的版本，文件从另一台桌面端取，没取齐就开打 | 网页，带两个电脑 | WebSocket | 分出胜负。然后再进一次房间取完其余的，第三次进房不用取 |
| 同上，打闯关的第一章 | 网页 | WebSocket | 240 帧后取消，其余同上 |
| 锁步 | 网页，带两个电脑 | WebSocket | 分出胜负 |
| 锁步。房间选了回滚，但网页一侧不支持 | 桌面端 | WebSocket | 240 帧后取消 |
| 回滚 | 网页，带两个电脑 | TCP，往返 60 毫秒 | 分出胜负 |
| 回滚 | 桌面端 | UDP，往返 120 毫秒 | 分出胜负 |

五个版本跑完后，再用第一个版本加两局回滚，开打 2 秒后弄断桌面端的线路。线路与版本无关，所以只跑一个版本。两局同时跑，约 40 秒：

| 线路怎么断 | 房主 | 除了打到分出胜负，还要看到 |
| --- | --- | --- |
| 掐断，3 秒内连不上 | 网页 | 网页看到桌面端离开又回来 |
| 12 秒不转发，也不断开 | 桌面端 | 桌面端自己发现并重连，网页看到它一直在线 |

锁步每 60 帧由中继核对两端的状态摘要。每局结束时再比较桌面端报告的帧号、摘要和结果。取文件的两局关掉直连，把中继的限速调到每秒 3 MB，所以时间不代表真实网速。在它们之前，两个桌面端在同一台电脑上直连取齐整个版本，输出的 `straight` 是双方是否直连，`took` 是直连和经中继各收到多少字节，`open` 是直连用了多少毫秒建好。最后再各关掉一方，确认全部经中继。输出的 `seated` 和 `ready` 是从加入到载入、到准备好各用了几秒，`megabytes` 是最后一次取了多少，`during` 是其余的文件有没有在对局中取完。最后检查引擎不同时桌面端被拒绝。锁步时中继的时钟调快到 4 倍，取文件的两局和回滚按真实时间进行，回滚的两局同时跑，五个版本合计约 15 分钟。回滚对局输出的 `again` 是桌面端和网页平均每帧重算几帧，`waited` 是停下等对方的次数。桌面端自己只有 TCP 线路。可以只跑指定的版本，例如 `node relay/qa-desktop.mjs vanilla ntsd`，也可以按版本分成两份同时跑。

#### 桌面端直连的日志

取齐文件时、没取齐就离开房间或退出程序时、给过的人断开直连时，以及回滚对局结束时，日志里各有一行 `[lf2-desktop] ways {…}`。里面没有任何网络地址：

| 项 | 含义 |
| --- | --- |
| `for` | `files` 是准备区里传的文件，`match` 是回滚对局 |
| `took`、`gave` | 只有传文件时有。进房以来收到和给出多少字节，依次是直连和经中继，只算文件的内容 |
| `seats` | 只有对局时有。其余每个人一项，`seat` 是他的席位，从 0 数起，没有直连的人也在内。下面几项写在每个人那里 |
| `direct`、`relay` | 直连和经中继各四个数：收到几条数据报、多少字节，发出几条、多少字节。同一个数据报两条路都发，所以两边大致相等，直连晚几帧才开始 |
| `open` | 每次呼叫到接通用了多少毫秒，没接通是 `null`，没试过直连是空的 |
| `via` | 对方用的是哪种地址：`host` 是他网卡上的，`srflx` 是中继告诉他的外部地址，`prflx` 是连通时才发现的，例如网页藏起来的局域网地址 |
| `trip` | 直连往返多少毫秒 |

在 worktree 里没有游戏资源，这几项都用 `LF2_DIST_DIR` 指向主工作区的 `dist/`。桌面端可执行文件不在 `target/desktop/` 时用 `LF2_DESKTOP_BIN` 指定。

### 量联机手感

同一套口径量回滚和锁步，数字才能放在一起比。需要本机的中继、两个网页和一个转发：

1. 启动转发，两页的联机服务都填它打印的地址。`--trip` 是到中继的往返延迟，`--jitter` 是每条消息最多再晚多少，单位都是毫秒。`--loss` 是丢失后重发的百分比，后面的消息都跟着等。`--drop` 是直接丢掉的数据报的百分比，只对回滚对局有意义。

   ```bash
   node relay/qa-line.mjs --port 18770 --trip 70 --jitter 20
   ```

   网页用网址参数 `ed` 选版本，例如 `?ed=vanilla`。写成 `edition` 不会报错，打开的是默认的凯特原版模式（`ver1`）。开局后用 `__lf2KateWeb.getEdition()` 核对，和结果记在一起。
2. 开局后，在前台那一页里运行 [qa-probe.mjs](../relay/qa-probe.mjs) 的 `probe`，它自己按左右键，默认 20 秒后返回结果。`ego-browser` 的 `page.evaluate` 最多等 15 秒，要先启动，过后再取。
3. 打开 `http://127.0.0.1:18770/` 看每页每秒最多发了多少条消息。

| 数字 | 从哪里量到哪里 | 分母 |
| --- | --- | --- |
| `latency` | 按键事件，到人物左右位置第一次改变的那帧画面。不含显示器的延迟 | 按键次数。2 秒内没动的单独计入 `missed` |
| `steps` | 相邻两帧画面的间隔，只取战局有推进的。一次推进多帧的另计入 `jumps` | 有推进的画面数 |
| `back` | 引擎为每个新的战局帧重算了几帧，没有修正的算 0 | 战局帧数。只有回滚对局有 |
| `pictures` | 每秒画了几次 | 量的总时长 |

`pictures` 明显低于屏幕刷新率时，这一页在后台或者机器太忙，其余数字不能用。记录期间不要截图，也不要编译。

2026 年 12 月 31 日的参考值，M4 Max、两个无界面 Chromium 网页、凯特原版模式（`ver1`）、抖动 20 毫秒，锁步的输入缓冲为自动，每组 14 秒。版本是推断的：当时网址误写成 `?edition=vanilla`，同样写法的其他几次测试打开的都是 `ver1`，而这一次没有记下指纹。

| 往返延迟 | 同步方式 | 按键到画面，中位 / 95% | 推进间隔，中位 / 95% / 标准差 | 需要修正的帧 |
| --- | --- | --- | --- | --- |
| 70 毫秒 | 回滚 | 12–16 / 27–32 毫秒 | 33.3 / 33.4 / 2.9 毫秒 | 9%，每次重算 3–5 帧 |
| 70 毫秒 | 锁步 | 169–173 / 210–227 毫秒 | 33.3 / 33.4 / 2.7–4.6 毫秒 | |
| 150 毫秒 | 回滚 | 16–20 / 29–31 毫秒 | 33.3 / 33.4 / 2.7–3.0 毫秒 | 10%，每次重算 5–8 帧 |
| 150 毫秒 | 锁步 | 267–277 / 301–310 毫秒 | 33.3 / 33.4 / 2.9–3.4 毫秒 | |

改动后台页面的推进时，把其中一页切到后台 30 秒，另一页的推进间隔应当不变。浏览器不能带 `--disable-background-timer-throttling` 之类的参数，否则和平时用的不一样。

### 几台电脑同房

[qa-rooms.mjs](../relay/qa-rooms.mjs) 让真实浏览器里的网页、Windows 桌面端和 macOS 桌面端进同一个房间，每局打到分出胜负。改动房间协议、兼容摘要、三种客户端的联机代码，或者更新部署的中继之后运行。前面几项都在一台电脑上，查不出不同系统、不同编译目标之间的差别。

三台电脑都要能连到同一个中继，需要 Node 22 以上。只有打开浏览器的那台要装 `relay/` 的依赖。所有客户端用同一个提交构建，资源来自同一份 `dist/`。桌面端的电脑上只放可执行文件、`dist/cas`、`dist/manifests`、`dist/guests`，以及 `relay/` 下的 `qa-rooms.mjs`、`detour.mjs`、`link.mjs`、`one-edition.mjs`、`ordered.mjs`、`rooms.mjs` 即可。

1. 在有浏览器的电脑上开着游戏页面（`python tools/server.py`），再启动主控。它用 `ego-browser` 打开页面，在“联机”面板里建房、选规则、准备和开始。先打印页面算出的 `room_build`，然后打印 `{"control":"六位数字"}`，等另外两台加入：

   ```bash
   npm ci --prefix relay --ignore-scripts
   node relay/qa-rooms.mjs lead --relay 中继主机 --web 18766 --tcp 18767 --udp 18768 --page http://127.0.0.1:18765/
   ```

2. 在两台桌面端的电脑上各启动一个 `seat`，`--name` 分别是 `win` 和 `mac`，`--control` 填刚才的数字。它们没有窗口，听主控安排，一直运行到主控结束。通过远程工具启动时要脱离它运行，否则工具重启会带走这个进程，剩下的对局都打不成：

   ```bash
   node relay/qa-rooms.mjs seat --name win --relay 中继主机 --tcp 18767 --udp 18768 --control 123456 --program target/desktop/lf2-desktop.exe --assets dist
   ```

3. 全部 73 局约 95 分钟，不包括要第二个网页的 21 局、没有它的传文件的 21 局和桌面端直连的 14 局。只有桌面端的对局与网页的对局同时进行。在主控的命令后面加名字的一部分，只打名字里有它的对局，例如 `ver3/web+win+mac` 或 `/survival`，`/ntsd/` 是 `ntsd` 不带客方的对局，`+ntsd/ +ver3/` 是所有带客方的对局。写全名时只打那一局。名字写错时列出全部对局。`--lockstep` 让自由对战也用锁步，不加时由房间按各人的客户端决定。
4. 两个网页的对局用来测[网页之间的直连](online.md#直连)，要指明名字才打，例如 `/direct page-reload`。在另一台电脑上也开着页面服务，那里要有 `dist/` 和 `ego-browser`，再启动一个叫 `page` 的 `seat`。它可以和那台电脑的桌面端同时运行：

   ```bash
   node relay/qa-rooms.mjs seat --name page --relay 中继主机 --web 18766 --tcp 18767 --control 123456 --page http://127.0.0.1:18765/
   ```

5. 名字带 `takes` 或 `late-guests` 的对局测向房间里的人取文件和中途开关互联，[网页](online.md#向房间里的人取文件)和[桌面端](online.md#没有房间的版本时)都有，也要指明名字才打。名字里没有 `page` 的 21 局不用第二个网页，文件在网页和桌面端之间或者两种桌面端之间传。`three-take` 还要第三个桌面端，`seat` 的名字是 `extra`，在哪台电脑上都行。取的一方不用另外准备：网页由脚本在本机 `--bare` 端口（默认 18769）上开一个网站，内容转自 `--page`，但只有一个版本的清单；桌面端用一个临时目录，里面只有一个版本，打完就删。两边都能直连时直接传，名字带 `by-relay` 的经中继传，限速照默认值时一局约 3 到 5 分钟，大部分时间在传。每台电脑的 `dist/` 都要齐全。

6. 名字带 `direct`、里面没有 `page` 的 14 局测桌面端的直连，也要指明名字才打，例如 `web+mac/versus/direct` 或 `/extra-takes`。这些局和其余带 `direct`、`half` 或 `older` 的局要求桌面端支持直连，不支持的程序会在这里失败，提示 `mac can find a direct way`。另外的席位照名字启动：

   - `extra` 是与 `mac` 在同一台电脑或同一个局域网里的另一个桌面端。
   - `older` 是还不支持直连的旧程序，用 `--program` 指向它。它的引擎和数据要与新的相同，即报告同一个 `room_build`。

   一次最多启动三个 `seat`，因为主控的房间只有四个位置。选中的对局合起来要的席位更多时，主控会列出来并退出，分成几次打即可。

   桌面端当房主、断线或者弄断它的直连时，经过本机的转发连中继，这时它问不到自己从外面看的地址，只有同一个局域网里的人连得上它。不同网络之间的直连用网页开房间的那几局测。

   不同网络之间不一定建得起直连，例如有一边的路由器对每个目标换一个端口。这时 `ways` 或 `near` 里的 `open` 全是 `null`，文件和对局都经中继，这一局算失败。先在同样两台电脑上用两个网页打 `web+page/versus/direct`，它也建不起来就是网络的问题，不是客户端的。

   macOS 15 起，由远程工具启动的桌面端可能没有“本地网络”权限，系统也不一定弹窗询问。这时它往同一个局域网里的其他电脑发什么都报 `No route to host`，系统自带的 `nc` 却连得上。`open` 可能全是 `null`，对方先发来过包时也可能接通，但时断时续，文件传不过来。在那台电脑的终端里启动 `seat` 就不受限制，或者让两台电脑经 Tailscale 之类的虚拟网卡互连。浏览器没有这个权限时，仍可能连得上，但别人查不到它的 `.local` 名字。

主控的安排也经过中继，用的是中继里另一个房间。桌面端报告的 `room_build` 与页面不同时，那一局直接失败。

版本写成 `ver3+ntsd` 的对局带着[客方](online.md#客方的角色)，两个版本的角色隔席轮换。页面能选的四种搭配都有闯关和生存。中继的 `rev` 小于 4 时，这些对局会失败。只有开房间的一端启动时就带着他们，其余的进房时才得知，桌面端要重新载入，所以先后报告两个 `room_build`，两个都要与页面算出的相同。

每局打印一行。名字依次是版本、成员、玩法、连法和中途发生的事，写在最前的成员是房主。`plain` 是桌面端开的默认房间，即没有电脑的自由对战。有失败时退出码为 1，其余对局照常进行。

| 字段 | 含义 |
| --- | --- |
| `frame`、`hash`、`result` | 最后一帧、状态摘要和结果，所有成员报告的都相同才算通过。`result` 是获胜的队伍，闯关通关是 `1`，`-1` 是全员倒下 |
| `checks` | 开局之后，中继每 60 帧核对过几次。锁步时有一次对不上，对局就会中止 |
| `rollback` | 本局是否用了回滚。只在自由对战而且各人的客户端都支持时才用 |
| `delay` | 网页收到的输入缓冲帧数 |
| `pressed` | 锁步时，网页发出了多少帧有按键的输入 |
| `corrected` | 回滚时，各人修正了几次、一共重算了多少帧 |
| `still` | 网页的对局停住超过 0.1 秒有几次、共多少毫秒，断线时等人也算在内 |
| `waited` | 回滚时，桌面端有几帧停下来等别人 |
| `away` | 从断线到重新坐下的毫秒数，由断线的一方计时 |
| `shown` | 对局期间，网页的联机按钮上先后出现过的字，不含秒数 |
| `ways` | 回滚对局里，每个人与其他各人之间怎样收发。`open` 是每条直连用了多少毫秒打开，没有打开的是 `null`，没有试过是 `[]`。`via` 是对方地址的种类：`host` 是局域网地址，`srflx` 是从外面看到的，`prflx` 是收到包才知道的。`trip` 是直连往返的毫秒数。`direct` 和 `relay` 各四个数：收到几条数据报、多少字节，发出几条、多少字节。旧的桌面端不报告 |
| `trips` | 各人到中继的往返毫秒数，20 次里有 19 次不超过它。两个人经中继往返大约是两人的数字之和，可与 `ways` 的 `trip` 比较 |
| `error` | 哪里不符合预期。对局已经打完时，后面照样列出其余各项 |
| `seen` | 名字带 `direct` 的对局，网页的“联机”面板在开局后 3 秒显示的其他席位的走法，弄断直连的在 9 秒时再看一次 |
| `near` | 传文件的直连：每条用了多少毫秒打开，最后一条的地址种类和往返毫秒数 |
| `gave` | 给了别人多少字节的文件，先是直连的，再是经中继的 |
| `took` | 取文件的网页用了多少秒、收到多少字节、分几次、其中多少字节是直连来的，以及退出后再进同一个房间时累计的字节数。从按下“取文件并加入”算到全部到齐，含对局的时间。第一个和最后一个字节数应当相同。取文件的桌面端写的是存下多少字节、为了取全进了几次房间、其中多少字节是直连来的，旧程序不报告，写 `null`。还没取全就被脚本结束的那一次它来不及报告，直连的字节数会偏小，以给的人的 `gave` 为准 |
| `before` | 从建房到开局的秒数，包括等所有人准备好。有人取文件时，主要是在等这一局要用的部分到齐 |
| `after` | 从开局到网页得知本局结束的秒数。`frame` 除以它约为 30，掉线期间画面不走，会低一些 |
| `reason` | 没有打到分出胜负时，网页得知的原因 |

- 网页的按键是发给画面的键盘事件：走向最近的对手，靠近后攻击。
- 无窗口的桌面端没有按键，也只会开默认的房间。名字末尾带连法的对局、闯关和生存，以及桌面端当房主的非 `plain` 对局，桌面端经过本机的一个转发，由它按固定的规律补上按键，并在建房时填写玩法和电脑。其余对局里桌面端直接连中继，站着不动。加了 `--lockstep` 时，桌面端当房主都经过转发。补上的按键只对锁步有效，回滚对局的按键在数据报里，转发改不了。
- 桌面端的房间只有 TCP。经 UDP 的对局由上面的转发把桌面端的 TCP 换成 UDP，网页则经过 [bridge.mjs](../relay/bridge.mjs)。
- 控制用的房间断开时，剩下的对局不再进行，最后一行的 `left` 是没打的局数。重新启动三个命令，加上没打的对局的名字。
- 闯关从最后一关打起，不是通关就是全员倒下，不会没完没了。`ver2` 的最后一关我方帮手太多，两样都等不到，所以没有闯关。`ver3` 的 3–1 和 5–1 要跳起来打中藏在空中的人才会继续，能不能等到结局看运气，所以带客方的闯关都打 1–1。
- 不测画面、声音、手感和有窗口的桌面端。

名字最后一段是中途发生的事。除了 `mac-without-rb`，这些对局都用回滚：

| 最后一段 | 发生什么 | 应当怎样 |
| --- | --- | --- |
| `web-away`、`win-away`、`mac-away` | 开局 4 秒后断线，4 或 6 秒内连不上 | 回来接着打完，各端结果相同 |
| `both-away` | 两边先后各断一次 | 同上 |
| `web-silent`、`win-silent` | 连接没有断，但 12 秒内什么都传不过去 | 自己重新连上，而旧的连接还在。其余同上 |
| `win-gone` | 断线后不再回来 | 45 秒后结束，其余人回到准备区，提示“玩家已离开，重新准备后可开局” |
| `mac-without-hold` | 断线的桌面端没有说过自己会回来，像旧版本一样 | 立即结束，提示“有玩家断线，本局已结束” |
| `mac-without-rb` | 桌面端没有说过自己会回滚 | 不断线，全员改用锁步 |
| `page-reload` | 对局中刷新网页 | 立即结束，网页提示“某某 离开了对局，本局已结束”，某某是刷新者的昵称，桌面端提示 `Player 3 left the match. The match is over.` 这样带席位号的一句，刷新的网页自己回到房间 |
| `direct` | 网页和桌面端两两直连 | 网页在对方席位上显示“直连”，每一对都直接收到过数据报，打完且各端结果相同 |
| `direct-broken` | 开局 5 秒后网页断开直连，也建不起新的 | 席位改为“中继”，接着打完 |
| `direct-silent` | 开局 5 秒后直连上什么都传不过去，也没有人被告知，像拔了网线 | 同上 |
| `direct-off` | 关掉“尽量直连”，桌面端用 `--no-direct` | 不建直连，经中继打完 |
| `direct-without-mac` | 三个人里只有 macOS 桌面端关掉直连 | 另外两人直连，与他之间只走中继 |
| `direct-with-older` | 房间里有一个不支持直连的旧桌面端 | 同上 |
| `direct-page-away`、`direct-mac-away`、`direct-web-away` | 直连开着时，一个人与中继断线 6 秒 | 回来接着打完。所有人都两两直连时，对局期间不停 |
| `page-takes-by-relay`、`web-takes-by-relay` | 网站只有一个版本的网页，进房时取整个版本，再取客方。关掉“尽量直连” | 全部经中继。取完玩法数据就能进房、准备和打完，图片和声音在后台接着取。到齐后再进一次不用再传。断开中继后，能自由对战，不能闯关 |
| `web-takes` | 同上，开着“尽量直连” | 给的人也能直连时大部分直连来，否则全部经中继，其余同上 |
| `page-takes-half-by-relay`、`mac-takes-half-by-relay` | 同上，直连来了 4 MB 之后网页把它断开，也建不起新的 | 剩下的经中继取，不重来 |
| `web-takes-half-by-relay`、`extra-takes-half-by-relay` | 同上，但没有人被告知，像拔了网线 | 同上 |
| `page-takes-guests` | 网站有房间的版本，没有客方 | 只取客方的部分。闯关不受限，因为版本是自己的 |
| `late-guests` | 所有人都进房之后，房主连着三次打开、关掉、再打开互联，另一个网页可能还在载入上一次的 | 各人最后都载入同一组角色，选了客方的角色，能打完 |
| `page-takes-late-guests`、`web-takes-late-guests` | 同上，而且另一个网页或者房主的网站没有客方 | 被问到之后只取客方的部分，其余与 `page-takes-guests` 相同 |
| `web-takes-late-guests-in-lockstep` | 同上，用锁步打 | 同上 |
| `late-guests-dropped` | 打开互联、各人都选好之后，房主又关掉 | 选了客方角色的人和电脑都换回房间自己版本的角色，能打完 |
| `page-takes-mac-quits` | 取文件的网页进房时有两个人能给，20 秒后桌面端离开 | 离开的人没给完的由另一个网页补上，最后到齐 |
| `page-takes-chapter`、`page-takes-waves` | 网站只有原版的网页，进房取整个版本，打闯关和生存 | 选定的一章或者全部波次到齐后才准备好，开打时只可能缺配乐 |
| `mac+web` 和 `win+web` 的 `web-takes` | 网站只有一个版本的网页，进桌面端开的房间 | 从桌面端取，其余同 `web-takes` |
| `mac-takes`、`win-takes-guests`、`mac-takes-chapter`、`win-takes-waves` | 只有一个版本的桌面端进网页的房间，取整个版本或者只取客方 | 取完玩法数据就能准备和打完，开打时不缺这一局要用的。一局里没取完的，再进一次房间取完，之后再进不用再传 |
| `mac+win` 的 `win-takes`、`win+mac` 的 `mac-takes`、`extra-takes` | 同上，给的一方也是桌面端 | 同上 |
| `mac-takes-by-relay` | 同 `mac-takes`，网页关掉“尽量直连”，桌面端用 `--no-direct` | 全部经中继 |
| `mac-takes-from-win`、`win-takes-from-mac` | 网页开房间，但不给别人文件，只有另一个桌面端能给 | 两个桌面端直接传，不同网络也可以 |
| `mac-takes-from-older`、`older-takes-from-mac` | 同上，给的或者取的是旧桌面端 | 全部经中继 |
| `win-takes-late-guests` | 同上，客方是所有人都进房之后才打开的 | 同上 |
| `three-take` | 三个只有别的版本的桌面端同时向网页取原版或 ver3，房间最多四人，这就是最挤的情况 | 各自的要求同 `mac-takes`。`still` 和 `waited` 都接近 0，也就是传文件不耽误对局 |

- 网页的断线由页面里包着的 `WebSocket` 完成，桌面端的由上面的转发完成。断线期间新的连接也会失败。
- `direct-silent`、`web-takes-half-by-relay` 和 `extra-takes-half-by-relay` 的直连由 [detour.mjs](../relay/detour.mjs) 弄断。它在桌面端那台电脑上，把经过的信令里的地址都换成自己的，直连上的包就都从它那里走，到时候一个也不放过去。客户端不需要配合，也不知道。
- 掉线的是网页还是别人，看 `shown`：自己掉线时是“重连中”，别人掉线时是“P2 掉线”之类。脚本会检查这两样。
- 对局太短、还没断线就分出胜负时，那一局算失败，再打一次即可。

## 全量检查

[tools/full_check.py](../tools/full_check.py) 收录 L1 与 L2 的全部命令，在 Windows、macOS 和 Linux 上用法相同。[手动 CI](#手动-ci) 的三个作业也调用它，步骤只在脚本里维护，单元测试会拒绝在工作流里另写检查命令。

```bash
python -m pip install -r requirements.txt
# 依次运行快速检查、桌面端和 Wasm 三个作业，与 CI 相同
python tools/full_check.py
# 再加上需要本机 dist/ 的测试
python tools/full_check.py all --expect dist
# 只运行一个作业，或者只运行某些步骤，名字用 --list 查看
python tools/full_check.py checks
python tools/full_check.py rust-test golden
# 完整输出写入日志，控制台只显示进度，摘要在每一步后刷新
python tools/full_check.py --log target/check.log --summary target/check.txt
```

- 某一步失败后仍运行其余步骤，最后汇总耗时、用例数和关键输出，有失败时退出码为 1。Wasm 构建失败时跳过产物校验与黄金哈希，避免拿旧产物得出结论。
- 在 8 核 16 线程的机器上，依赖已编译、切换到另一个分支时约 3.5 分钟，几乎没有改动时约 1 分钟，加上真实资源测试再多约 2 分钟。机器繁忙时可能慢十倍以上，不要与其他编译同时运行。
- 单个步骤默认最长 30 分钟，超时会连同子进程一起结束，用 `--step-minutes` 调整。
- 运行期间不要修改文件。脚本检查的是工作区当前内容，有未提交改动时会在摘要里标明。
- 没有安装 `wasm-opt` 时只打印警告，检查照常进行。
- 默认不运行 `assets` 作业，摘要会写明。它包含[真实资源测试](#真实资源测试)和[联机两端的逐帧比较](#联机回归)。改动玩法、数据解析、渲染、音频或联机时用 `all`。
- 不包括 L0 的暂存差异检查、`assets` 作业以外的 L2.5，以及 L3。

### 谁来运行

CI 只由用户本人触发。代理不得运行 `gh workflow run` 或 `gh run rerun`，也不得通过 API 等其他方式触发。

- **合并前**：代理用检查脚本在[远程执行机](#在远程执行机上运行)或本机完成 L1 与 L2 的全量验证，开发时只跑 L0 和与改动直接相关的用例。检查的提交就是准备合并的提交，之后又改了代码要重新检查，只改文档时补跑 L0。改了玩法或游戏数据的，另外[跑原版对拍](#合并前跑原版对拍)。
- **合并时**：分支落后于 `main` 但没有冲突时直接合并，不必先合入 `main` 重测。出现冲突时才合入最新 `main`，解决后重新测试。
- **合并后**：对 `main` 再跑一次全量检查，确认合并后的整体结果。失败时先修复 `main`，再合并其他分支。
- **需要 CI 时**：向用户说明原因、分支和要勾选的[输入项](#手动-ci)，由用户触发。常见情形是需要 Linux 上的结果，或者手边缺少 Windows 或 macOS。

### 编译目录不能跨检出共用

**每份检出使用自己的 `target/`，不要用 `CARGO_TARGET_DIR` 或 `build.target-dir` 让多份检出或 worktree 共用。** Cargo 分不清不同检出里同名的 crate，只看源文件的修改时间是否晚于上次编译。另一份检出先编译过之后，这里的测试可能直接运行它的程序，得到假的通过或失败，也看不到任何提示。

| 做法 | 结果 |
| --- | --- |
| 同一份检出里用 `git switch` 或 `git checkout` 切换提交 | 安全。Git 会更新变动文件的修改时间，Cargo 随之重新编译 |
| 多份检出各用默认的 `target/` | 安全 |
| 多份检出共用一个编译目录 | **不安全**，会拿到另一份代码的测试程序 |
| 用 `cp -p`、`rsync -a` 或解压归档换回旧源码 | **不安全**，修改时间没有变新，Cargo 认为不用编译。换回后 `touch` 这些文件 |

- 检查脚本和 `build_engine.py` 总是编译到检出内的 `target/`，忽略环境里的 `CARGO_TARGET_DIR`。直接运行 `cargo` 时没有这层保护。
- 单独运行 `golden` 或 `artifacts` 步骤时，脚本会先编译，不会拿上一个提交留下的 Wasm 比对。直接运行 `node tools/qa_golden.cjs` 前要自己先构建。
- 验证「修复前会失败」时，确认输出里出现了 `Compiling lf2-…`，再相信结果。拿不准就运行 `cargo clean --workspace`，只清掉本仓库的 crate，第三方依赖不必重编。

### 磁盘空间有限时

多个 worktree 并行开发时，最先占满磁盘的往往不是编译输出，而是对拍记录、批量截图和临时克隆。写满后连普通命令都无法启动，影响同一台机器上的所有任务。

- 批量任务开始前看一眼可用空间（`df -h`）。产物放在临时目录，用完就删。
- 一份检出的 `target/` 可达几 GB 到二十几 GB。本机装了会把编译输出移到外置盘的工具时，`target` 是符号链接，这部分不占系统盘。用 `ls -ld target` 确认。
- `target` 是符号链接时，删掉链接并不释放空间，要用该工具自己的清理命令。移除 worktree 后，也要清掉它留在外置盘上的那一份。
- 全量检查和批量试跑[放到远程执行机](#在远程执行机上运行)，本机只做针对性的编译与测试。
- 腾空间只删自己创建的内容，不动 `dist/`、别人的 worktree 和用户的文件。

### 覆盖的系统

代理的检查在 Windows 与 macOS 上进行，**Linux 只有用户触发 CI 时才覆盖**。改动音频后端、窗口、文件路径、网络或依赖时，在 PR 中写明没有在 Linux 上验证。工作流本身的改动也只能由用户下次触发时确认，合并前核对 YAML 结构，并确认脚本能在各平台运行。

### 在远程执行机上运行

执行机上可以放一个共用的排队入口，所有分支在同一份检出里依次切换，编译输出留在这份检出的 `target/`，增量检查很快，也[不会串用](#编译目录不能跨检出共用)。不要把其他检出的编译目录指向这里。入口脚本、主机名和目录由维护执行机的人保管，不写进仓库。使用方法：

1. 推送工作分支，把分支名或提交号交给入口，需要时再附上作业或步骤名。入口立即返回，在后台排队，检出后调用上面的检查脚本。
2. 结果以 `<分支>-<提交>` 命名。`.txt` 是摘要，第一行为结论，依次可能是排队中、进行中、全部通过、未通过或未完成。`.log` 是完整输出。
3. 未通过时先看摘要末尾摘录的关键输出，不够再到 `.log` 里搜索步骤名。未完成表示没有得出结论，例如排队超时或分支没有推送，按摘要里的原因处理后重新提交。

同一时间只运行一个全量检查，压测计时期间也会等待。占用以共享目录中的 `BUSY-*.txt` 标记为准，不要删除别人的标记，除非确认对方已经结束。

#### 任务资源放在哪里

- 检出、产物和结果统一放在执行机用户主目录下的一个固定目录里，每个项目一个子目录，不散落在主目录或系统临时目录。目录名由维护执行机的人告知。
- 正在跑的任务不中途搬迁，现有的检出和编译缓存用到结束。需要换位置时，等没有进程使用再搬。
- 全部工作结束后清理这个目录，由维护执行机的人统一做。在那之前不要清别人的检出和结果，里面可能有还没取回的证据。
- 一台不够用时可以分给多台。要互相比较的计时留在同一台上测。
- Rust 编译可以用缓存管理工具，让它给每份检出单独的编译目录并负责回收，仍然不能[共用一个 `target/`](#编译目录不能跨检出共用)。

## 手动 CI

[工作流](../.github/workflows/ci.yml)只由[用户本人触发](#谁来运行)，推送、PR 和定时任务都不会启动它。工作流负责准备环境，检查步骤全部来自[检查脚本](#全量检查)。L2.5 与 L3 不在 CI 中进行。

| 输入项 | 默认 | 作用 | 作业耗时（冷缓存 / 热缓存） |
| --- | --- | --- | --- |
| 无需开启 | 始终运行 | 脚本的 `checks`：工具链版本、忽略规则、Python、网页脚本、联机中继和除 `lf2-desktop` 外的 Rust 测试，其中包括黄金哈希 | 约 2.5 分钟 / 80–145 秒 |
| `lint` | 开 | 各作业中的 `cargo fmt` 与 clippy，关闭时传入 `--no-lint` | 已计入各作业 |
| `desktop` | 开 | 脚本的 `desktop`：对 `lf2-desktop` 运行 clippy 与测试，与快速检查并行 | 约 2.5 分钟 / 40–90 秒 |
| `build_wasm` | 关 | 脚本的 `wasm`：两遍 wasm32 clippy 与 L2 全部步骤，含原生与 Wasm 的黄金哈希对拍，与快速检查并行 | 约 2 分钟 / 50–95 秒 |
| `os_matrix` | 关 | 快速检查与桌面端检查在 macOS 与 Windows 上也各跑一遍，Wasm 作业仍只用 Linux | 快速检查约 3.5 分钟，桌面端冷缓存约 2–4 分钟、热缓存约 1–1.5 分钟，三个系统并行，macOS 运行器有时要排队 |

在 Actions 页面选择 **Run workflow**，或由用户在终端运行：

```bash
# 默认：快速检查、lint 与桌面端
gh workflow run ci.yml --ref main
# 改动引擎、Wasm ABI、加载器、渲染或构建脚本时追加 L2
gh workflow run ci.yml --ref main -f build_wasm=true
# 改动桌面端、网络、文件路径等平台相关代码，或升级工具链时追加多平台
gh workflow run ci.yml --ref main -f os_matrix=true
# 只看测试结果，跳过 lint 与桌面端
gh workflow run ci.yml --ref main -f lint=false -f desktop=false
```

用 `gh run view <运行编号> --log-failed` 查看失败日志，每个作业的日志末尾有汇总。三个作业互相独立，各作业内的步骤在前一项失败后仍会执行。macOS 作业排队满 15 分钟仍未分到运行器时会被 GitHub 取消，提示 `The job was not acquired by Runner of type hosted even after multiple attempts`。这时整次运行显示失败，但一个步骤都没有执行，不是代码的问题，请用户用 `gh run rerun <运行编号> --failed` 只重跑这一项。

本地用 `--workspace` 一次检查全部 crate。脚本把 `lf2-desktop` 拆成单独的作业，因为它在 Linux 上需要额外的系统库。两者合起来的覆盖范围相同。

工具链版本同时写在 `rust-toolchain.toml` 和工作流的 `RUST_TOOLCHAIN`，升级时一起修改，检查脚本会核对两处是否一致。所有 action 按完整提交固定。Rust、pip 和 npm 依赖均有缓存，工作区自身的 crate 每次重新编译。

GitHub 按分支隔离缓存，工作分支能读取 `main` 的缓存。一次运行的 Rust 缓存合计约 1 GB，开启 `os_matrix` 时约 2 GB，仓库总额度默认为 10 GB，因此 Rust 缓存只由 `main` 写入，工作分支只读，首次运行就能恢复 `main` 的依赖。改动 `Cargo.lock`、任一 `Cargo.toml` 或工具链的分支会从 `main` 的旧缓存部分恢复，每次重编变化的依赖，合并后在 `main` 上运行一次即可更新。macOS 与 Windows 的缓存需在 `main` 上开启 `os_matrix` 才会写入。依赖每变化一次，`main` 就多留一份旧缓存，总量接近额度时由 GitHub 从最久未使用的开始淘汰，不必手动清理。

PR 或 MR 中按级别注明执行环境、步骤、实际结果、失败原因与修复后的复测情况。明确列出跳过的项目和原因，结论只覆盖已经验证的行为。

## 已知未覆盖的范围

下面这些到目前为止没有人测过，或只测过一部分。改动碰到其中一项时，在 PR 里写明，不要当作已经验证。测过之后更新这张表。

| 方面 | 没有测到的 | 已经测到的 |
| --- | --- | --- |
| 浏览器 | Safari 和 Firefox 的声音、菜单与网页布局，Firefox 的真实对局 | 场景截图与声音只在 Chromium 内核的浏览器里核对。Safari 的对战画面和 Firefox 的测试画面核对过[渲染路径](rendering.md)是否逐像素相同 |
| 手机 | 真手机。没有触屏操作，目前只能看 | 在 Chrome 里模拟手机的窗口尺寸与触摸，检查排版 |
| Android 应用 | 真手机、真手柄，声音用耳朵听，只支持 OpenGL ES 3.0 的手机，Android 16 以外的系统，打开时间很久以后被系统收走内存再回来 | Android 16 的模拟器上，两个应用从安装走到打完一局，用 `uinput` 造的手柄玩，反复切到后台再回来，返回键，Vulkan 与 OpenGL ES |
| 桌面端的触屏 | 真触摸屏，也没有在窗口里注入过触摸。系统的触摸到引擎之间只有几行转换没有走过 | 用例按窗口像素报告手指，走菜单、对局、房间和左上角的菜单。手机、平板、小窗口几种大小的画面离屏画出来看过 |
| 桌面端 | Linux 的窗口、画面和声音，macOS 的逐场景画面，Windows 100% 与 150% 的系统缩放 | Windows 200% 缩放下的逐场景画面。macOS 打开过，Linux 只由用户触发 CI 时编译并运行测试 |
| 联机人数 | 各端的画面没有逐帧比较。五名以上真人只用合成数据检查过按键归属 | 两到四名真人在网页里开局，加电脑最多八人，打过对战、闯关和生存。每人都控制自己的角色，断线重连之后也是，隔一段比较一次各端的状态，都一致。断线由脚本造成 |
| 联机线路 | 网页直连：经公网、不同运营商、手机网络，Safari 和 Firefox，手机切到后台，三人以上分别在不同的电脑上。macOS 第一次直连时问是否允许访问本地网络，点允许或不允许以后的情形 | 同一台机器上的中继与回滚，三个标签页两两直连。同一局域网里 macOS 与 Windows 的两台电脑直连打完整局，中途断开中继 8 秒后接着打，两端结果相同。同一局域网的两台电脑上，两台 macOS 桌面端、网页与 macOS 桌面端、网页与 Windows 桌面端都直连打完整局，也直连取过文件，桌面端查得到另一台电脑上浏览器的 `.local` 名字，Windows 开着代理隧道时用的是隧道旁边的内网地址。两个不同网络之间，两台 macOS 桌面端经服务器上的中继见面后，穿过两边的路由器直连打完整局、取过文件，两边的路由器都不换端口。断线由脚本造成，丢包、乱序由合成用例模拟 |
| 闯关 | 第一章以后，没有不改血量、用按键打过。ver3 和 ntsd 的第一章也没有这样打通：ver3 的 1-1 最后会击倒所有人；ntsd 由脚本削过 1-4 首领的体力，仍输在 1-5。脚本只会走近和出拳，输了说明不了能不能打过 | 不改血量，脚本按真实按键操作一名玩家，带三名电脑，在 vanilla、ver1 和 ver2 打通了第一章。改了血量后，除 ver3 外都用按键打过前两章。引擎 AI 带辅助打完了除生存外的全部关卡。不带辅助的队伍由普查运行 |
| 结算 | 闯关和混战打成平局 | 胜、负、通关、挑战结束、中途退出。对战的平局榜五个版本都拍过，由脚本把双方体力同时清零。淘汰赛遇到过平局，会重打 |
| 长时间运行 | 连续运行超过 20 分钟 | 在一个标签页里连续运行 20 分钟，打 35 局、换 11 次版本，画面和内存正常 |
| 贴图 | 约 1003 张 `*_mirror.bmp` 没有打包，画面向左时一律直接翻转。它们与翻转的结果是否相同没有比过，需要原始资源包 | 朝右的贴图由[资源引用审计](asset-audit.md)逐帧核对 |
| 原版基准 | NTSD 当年自带的程序手上没有，对拍只能说明它的数据放进 2.0a 会怎样 | vanilla 和凯特三版与 2.0a [逐帧对拍](original-parity.md)，凯特三版自带的程序就是反编译的这一份 |
