# 本地战斗回归

[分级测试计划](testing.md) · [本地资源](resources.md)

[全量检查](testing.md#全量检查)运行合成单元测试、黄金哈希比对与跨端编译检查。需要游戏数据的实战在本机完成。纯 Rust 引擎通过 `lf2-wasm --features qa` 输出统一的 `target/qa/qa.wasm` 及 CommonJS 加载器（`target/qa/qa.cjs` 与 `target/qa/qa_skills.cjs`），在 Node.js 中逐次调用真实仿真与软件渲染函数，省去浏览器定时与音频设备。技能观测点通过泛型 `SimObserver` 零开销挂载，仅在 `--features qa` 构建中启用。

## 准备

备齐五版 `dist/` 并激活 Python 虚拟环境，使用纯 Rust 构建脚本编排 QA 产物。先跑单版，资源足够再并行。长关卡可能消耗数分钟 CPU，`--budget` 限制单局游戏帧数。

```bash
python tools/build_engine.py --release --qa
run=$(mktemp -d)
python tools/qa_moves.py dist "$run/matrix.json"
```

## 一次跑完全部角色

[qa_sweep.py](../tools/qa_sweep.py) 从清单与关卡表解析所选版本的全部角色和关卡，自行生成矩阵，再把后面几节的命令拆成独立任务并行执行，无需逐个角色手写命令。一个任务失败、超时或触发 Wasm 陷阱时，其余任务照常继续，最后以非零退出码提示。用同一输出目录重跑会跳过已成功的任务。

```bash
target/desktop/lf2-visual run --out target/visual --editions vanilla,ver3
python tools/qa_sweep.py dist "$run/sweep" --editions vanilla,ver3 --jobs 2 --reached target/visual
python tools/qa_sweep.py dist "$run/sweep" --editions ntsd --characters 1,3 --steps anomaly,stage --seeds 1,2,3
python tools/qa_sweep.py dist "$run/sweep" --summary-only
```

`sandbox` 和 `anomaly` 把角色直接摆到起手帧，对局里未必走得到那里。`--reached` 指向[逐帧画面核对](#逐帧画面核对)的输出目录，用真实按键的记录逐例核对，汇总按[起手方式](#起手方式)分开统计。不给这个选项时，全部用例都算“摆位，未确认可达”。其余步骤都从正常开局打起，不受影响。

| 步骤 | 内容 |
| --- | --- |
| `data` | 不启动引擎，静态核对帧跳转、生成对象、关卡出生帧、贴图编号与位图尺寸 |
| `sandbox` | 按“招式与配套对象”一节的完整流程处理整版矩阵 |
| `anomaly` | 每招跑一局并多空转 300 帧，审计对象与贴图，按 `--verify` 间隔重放同一局 |
| `stage` | 每个角色都用全部种子从第一大关打起，其余大关的起点与种子轮流分配，每个起点都有多名角色覆盖 |
| `alone` | 每个角色不回血，从每个大关各打一局，种子轮流分配。最接近真人的打法，停住的局单独列表 |
| `team` | 真人带一到三名电脑队友闯关，见[带电脑队友](#带电脑队友) |
| `campaign`、`survival` | 由高伤害角色连续闯关，并跑生存模式的百波循环 |
| `repeat` | 在另一个进程里重跑部分闯关局，除 `ms` 和 `hash` 外必须逐字段一致 |
| `extras` | 2xPlus 音乐盒出口 |

- 汇总写入输出目录的 `summary.md` 与 `summary.json`，招式统计另有 `skills.json` 和 `cases.csv`。每个任务的命令和报错保存在 `tasks/`，可直接复制命令单独复现。
- 审计记录对象池峰值、停在未定义帧的对象、贴图表外的 `pic`、长期静止的攻击类对象、长时间不换帧（`frozen`）或在两到四帧之间打转 2000 帧以上（`looping`）的人物、越界的血量与坐标，以及结束时的残留，并注明是哪个父对象的哪一帧生成的。它只列出线索，隐身帧和常驻特效也会出现，需要对照数据或画面判断。`looping` 有两种已知情形：忍者版的砂之怪物（39 号，275 起）躺着等人来打，ver3 的凯特邪鬼（52 号，120、121 起）抓着不停回血的玩家。`cast` 是结束时的人物清单，主角与关卡敌人排在前面，停住的局先看它。单局可用 `qa_anomaly.cjs` 或 `qa_stage.cjs --audit` 重放。
- 审计里有两个状态哈希。`hash` 是完整的 `state_hash64`，包含空槽位的内容。单机开新局只释放对象槽位，不清除里面的内容，所以同一局排在不同的对局后面，`hash` 就会不同。`liveHash` 不计空槽位，只保留合体期间留在空槽位里等待分离的人物，因此能跨进程比较。上一局的内容若真的影响了战局，会改变场上对象、随机数或关卡进度，`liveHash` 仍会不同。沙包重放紧接在原局之后，仍然比较两个哈希。
- `stalled` 表示同一阶段停留超过 `--stall` 帧，`tick-budget` 表示用完了 `--budget`。两者都不等于卡关：引擎 AI 有时打不到剩下的敌人，要等约 1000 帧后夹具接手，2xPlus 第一大关有 28 个阶段，也往往需要更大的预算。先看汇总中停住的位置和剩余敌人，再判断原因。`finale` 是特殊小节的正常结局，这两种情形见[闯关](#闯关)。
- `not-selectable` 表示引擎没有把这个角色放进选人名单，例如模板和只能被召唤的傀儡，玩家无法用它闯关。它们只参与沙包、异常审计和目检。
- `--jobs` 默认不超过 4。单个进程通常不到 100 MB 内存，主要消耗 CPU，机器繁忙时先调低。无限 MP 下鲁道夫的分身会继续分身，占满对象池，单局比其他角色慢几十倍，属于正常现象。

### 放到另一台机器上跑

五版全量首轮约 21 万局招式、6 百多局闯关，在 8 核 16 线程的桌面机上以 14 个进程约需 7 分钟，适合放到空闲的多核机器上。各步可重复执行，换用新提交时从拉取代码开始。先进入执行机上[本项目的任务目录](testing.md#任务资源放在哪里)。以下为 Windows 的 PowerShell 写法，其他系统把目录联接换成 `ln -s`。

```powershell
git clone 仓库地址 lf2-web-qa
cd lf2-web-qa
git switch 待测分支
mkdir dist
cmd /c mklink /J dist\cas 资源目录\cas
cmd /c mklink /J dist\manifests 资源目录\manifests
python tools/build_engine.py --release --qa
cargo build --profile desktop -p lf2-visual
target\desktop\lf2-visual run --out target/visual --editions vanilla,ver1,ver2,ver3,ntsd
python tools/qa_sweep.py dist target/sweep --jobs 14 --seeds 1,2,3 --reached target/visual
```

- 资源目录只需要 `cas/` 和 `manifests/`，用“流畅度压测”一节的 `stress_host.py` 传送。多个检出可以联接同一份资源，普查只读不写。资源可以共用，[编译目录不行](testing.md#编译目录不能跨检出共用)。
- 首次运行时 `rustup` 会自动安装仓库固定的工具链。`wasm-opt` 可以不装，结果相同，只是稍慢。矩阵和普查脚本只用 Python 标准库，Node.js 24 或更新版本均可。
- 进程数留出一两个线程给系统。机器上同时有人测量流畅度时先错开，满载会让对方的计时失真。
- 看结果先读 `summary.md`，再用其中的命令在任一台机器上重放单局。逐帧结果与平台无关，不同系统上的同一局应当逐字段一致，可用来核对两边的代码和资源是否相同。

## 分身、幻术、天照与再战

已构建普通 QA 版本、备齐五版资源时，先运行 `node tests/qa_combat.cjs`。通常只需几秒，无需生成完整招式矩阵。覆盖分身在召唤特效消失后的归属、追击和本体阵亡，幻术的单张贴图编号与纵深命中，天照的自动发动、提前发动和收招。五版均跑局中恢复、胜负结算、连续再战、随机阵容、暂停、锁定、闯关和生存模式。

另留数分钟在 Ego 中按键实测，每次都保留画面并逐张检查。测试构建的对象记录只用于核对时机、血量和归属。

- 火影忍者版中让鸣人按防下跳。分别在烟雾散去、分身追击和本体倒下时观察，区别起手被打断、分身受伤和全体突然消失。本体倒下后分身应当一起倒下，这是[忍者版的例外](original-parity.md#忍者版的分身随主人倒下)，其他版本的分身会继续战斗，对战也要等它们都倒下才结束。
- 鼬按防前跳，分别测试同一横线命中、错位落空、目标位于远端墙边。检查起手白光、命中时的写轮眼图案、受击与镜头复位。
- 鼬按防下跳后松开，检查黑焰出现和扩散，再按攻、跳或防收招。另测起手时再按防提前发动。
- 本地结算时分别用功能面板、F7 和 Option / Alt + 7 再战，核对双方血蓝、地图、阵容、音频和闯关起点：再战从最初所选的关卡重来，看完战绩榜回到对局选项时则停在打到的那一关。确认局中按 F7 不重置进度。

## 招式与配套对象

```bash
for ed in ver1 ver2 ver3 ntsd vanilla; do
  node tools/qa_skills.cjs "$run/matrix.json" "$ed" "$run/$ed.jsonl" &&
  node tools/qa_confirm.cjs "$run/matrix.json" "$ed" "$run/$ed.jsonl" "$run/$ed.confirm.jsonl" &&
  node tools/qa_geometry.cjs "$run/matrix.json" "$ed" "$run/$ed.jsonl" "$run/$ed.extra.jsonl" || break
done
node tools/qa_partners.cjs "$run/matrix.json" "$run/ntsd.partners.jsonl"
python tools/qa_report.py "$run/matrix.json" "$run"
```

- 角色、变身来源、起始状态、按键、目标帧和朝向共同区分用例。等价的来源帧选代表，`source_frames` 保留原集合。基础攻击也可能随机选择不同起始帧。
- 每次开新局。测试装置布置起手帧、握持或空中条件，按键交给引擎处理，所以看结果前要先核对[起手方式](#起手方式)。状态变身从触发帧开始，复制走抓取、还原与再复制，合体使用配对角色。辅助人物可直接布置在测试场上。这里不能验证从选人菜单开始的全部连招时机。
- 对手由静止的第二位玩家控制，拥有一百万点生命，每帧记录伤害并恢复。轻按用五个距离和五组伪随机序列，持续或循环动作加测按住 42 帧。每次观察 90 至 360 帧，恢复待机后可能提前结束。
- `no-damage` 表示本次站位未扣血。`confirm` 在有命中的位置重试五次，并用受伤友军和不按键的对照核对治疗。缺失引用只验证能否安全拒绝。`extra` 补测前后、纵深与空中落点，部分延迟投射物使用超出正常跳跃高度的人工落点。
- `partners` 复验 NTSD 的傀儡、分身专用判定以及抓取关系，全程只用按键：从开局走近、抓住对方或召出傀儡与分身，再打出这一招。检查对应实体受到的作用和无按键对照，保留普通人形沙包结果。
- `cases.csv` 可按用例查询。`skills.json` 的 `starts` 按起手方式分成两份，其中 `errors` 记录执行异常，`unconfirmed` 记录仍待核对的伤害候选。`only_placed_damage` 是摆位时有伤害、按键打出来却没伤到人的用例，多半只是当时没打中，要下结论先用按键重放。检查 `checks` 中各类复测次数与命中次数的差异。统计不能证明每个变体在实战中都能打中，伤害平衡、随机散射、完整连段和逐帧表现仍需人工复核。

### 起手方式

把角色摆在某一帧再出招，测的是“假如有人在这一帧”，不是对局。走不到的帧会给出错误的结论：曾有抓人伤害、投掷和飞行道具三次因此误判。所以先核对，再看结果：

```bash
target/desktop/lf2-visual run --out target/visual --editions vanilla,ver1,ver2,ver3,ntsd
python tools/qa_reach.py "$run/matrix.json" target/visual "$run/checked.json" --list
```

[qa_reach.py](../tools/qa_reach.py) 给每个用例写上 `start`，后面几步改用 `checked.json`：

- **按键走得到**：按键对局里出现过同一角色的同一帧，抓着人、被抓的关系也相同，并且这一招就是从那里打出来的。变身后的用例还要见过那次变身。`damage` 是按键打出这一招时对手掉的体力。来源帧有多个时换用见过的那一帧，原来的记在 `posed_frame`；离地与否也按见到的改正。
- **摆位，未确认可达**：其余的全部归入这里，`reason` 是 `form`（没见过这个变身）、`pose`（没见过这个姿势）、`command`（姿势到过，这一招没有打出来）或 `unchecked`（没有核对）。没见过不等于走不到，但在用按键打出来之前，不能拿它的结果下结论。

核对只管起手。对手站在哪里、离地多高仍是布置出来的，`lifted` 单独列出只在有人被摆到空中时才命中的用例。

## 视觉验证与方向对照

先按前文构建 `target/qa/` 并生成矩阵。在项目虚拟环境额外安装 Pillow 10.1 或更高版本。纯 Rust `qa.wasm` 内置 `794×550` 软件渲染器并将关键帧 BMP 写入内存 VFS，无需 SDL2 或复制源码目录即可直接运行视觉回归。全量图集预留磁盘与目检时间，先运行单版再决定并行度。

```bash
python -m pip install 'Pillow>=10.1'
node tests/qa_rudolf.cjs "$run/matrix.json"
node tests/qa_spread.cjs "$run/matrix.json"
for ed in vanilla ver1 ver2 ver3 ntsd; do
  python tools/qa_visual_catalog.py . "$run/matrix.json" "$ed" "$run/$ed-guide" || break
  python tools/qa_visual_variants.py . "$run/matrix.json" "$ed" "$run/$ed-variants" || break
done
```

- 先按清单角色编号和招式下标核对所有卡片。逐条查看起手、效果和后续姿态。合体及同一逻辑更新内跳转的招式需要对照进入事件和可见的前后帧。
- 再核对每个入口、方向和按键时长。图中 `t` 为轻按，`H` 为长按。每张图同名 JSON 提供用例、站位、动画帧及实际伤害。命中闪光、隐身帧和局部取景都有可能遮挡角色。
- 需要全景时将 `[{"index":0,"held":1,"seed":1,"distance":62}]` 这样的选择数组存入 JSON，给 `qa_visual_variants.py` 追加 `--selection 选择.json --timeline` 并指定新输出目录。每行最多展示六个阶段。用 `node tools/qa_visual.cjs . 矩阵.json 版本 输出目录 选择.json` 保留全画幅 BMP。
- 固定距离没有扣血时按实际高度、纵深和生成位置重试，对称问题用相同种子和站位测双向。图集和复拍记录留在本机，公开仓库不存游戏画面。`ego-browser` 的实机检查还要覆盖屏幕布局、操作、音频和真实帧间衔接。

## 未定义帧普查

对象进入 `.dat` 没有定义的帧后没有画面，只剩一个影子。改动对象生成、切帧、落地或随机掉落时，用这项普查确认没有对象长期停在这种帧上。

```bash
cargo test -p lf2-gameplay --release --locked --test missing_frame_census -- --ignored --nocapture
```

五版同时运行，包含两项。第一项让全部可选角色分组进行八人电脑对战，再打前四个大关的开头。第二项逐条重放数据里每个指向未定义帧的 `next`、`opoint` 和关卡 `act`，并把每种对象分别放到它没有定义的每一个帧号上。编译完成后，两项在空闲的 8 核 16 线程机器上合计约 3 秒，笔记本或繁忙时可能要几十秒。资源默认取上级目录中的 `dist/`，也可用 `LF2_DIST_DIR` 指定。

输出列出每种对象停在哪个未定义帧、累计多少帧、其中多少帧有影子，以及单个对象的最长停留。最长停留超过 150 帧即失败。被抛到空中的石头要等落地才恢复，被拿在手里的武器也会短暂经过未定义帧，这两种都属正常。石头接连生成时会复用同一个槽位，每块只存在一帧，却会连成几十帧的一段，审计里的 `longest` 也是如此。重放结果中，`Recovered` 表示回到已定义的帧，`Removed` 表示对象被清除，`Unused` 表示这条引用没有触发，`Stuck` 即失败。关卡里的人物只允许 `Recovered`，否则该阶段无法通过。

合成数据用例 `cargo test -p lf2-gameplay --locked --test undefined_frame` 不需要资源，覆盖下落、落地、清除、手持武器、燃烧烟雾、武器与飞行物受击、人物恢复和关卡首领出生。

### 凯特三版的地震类招式

Mark 的「地震冲击」及其二段和 Monk 的「大地震」会发出冲击波，冲击波每 4 帧在脚下生成一块石头，石头的出生帧未定义。石头下一帧就落地，随即被冲击波打碎，冲击波自己也因此停顿 3 帧，所以射程有限。原版 2.0a 的战斗循环用同一份数据跑出来也是如此。改动落地、武器受击、命中停顿或飞行物走帧后，运行下面的用例：

```bash
cargo test -p lf2-gameplay --release --locked --test shockwave_stones -- --include-ignored
```

用例固定了三个招式在五个距离上首次命中的帧、受击者的最低血量和冲击波的最远距离。其中的合成数据用例不需要资源。

最远距离依次为 300、90 和 435。用例里的数值都取自[原版的战斗循环](original-parity.md)，三个版本完全相同。失败时先查是哪条规则偏离了原版，不要直接改数值。最容易影响这些招式的是[三条时序规则](original-parity.md#三条时序规则)。

四个关卡的首领出生在未定义帧上，修改关卡生成或人物切帧后用下面的命令确认仍能过关：

```bash
node tools/qa_stage.cjs --edition ntsd --fighters 50 --start 1 --seeds 1,2 --budget 14000 --assisted --stop-after 1 --require-clear
node tools/qa_stage.cjs --edition ver1 --fighters 51 --start 22 --seeds 1,2 --budget 30000 --assisted --stop-after 1 --require-clear
node tools/qa_stage.cjs --edition ver2 --fighters 52 --start 47 --seeds 1,2 --budget 30000 --assisted --stop-after 1 --require-clear
node tools/qa_stage.cjs --edition ver2 --fighters 52 --start 31 --seeds 1,2 --budget 30000 --assisted --stop-after 1 --require-clear
```

## 逐帧画面核对

[lf2-visual](../crates/lf2-visual/src/main.rs) 用真实按键打出每个角色的全部动作和招式，把途中出现的每个对象（人物、武器、飞行道具、特效、分身）逐帧核对一遍，并拼成总览图。它不依赖浏览器，发现和总览图与线程数无关。

```bash
cargo build --profile desktop -p lf2-visual
target/desktop/lf2-visual run --out target/visual --editions vanilla --fighters 1,8 --opponents 3 --crowds 0
target/desktop/lf2-visual run --out target/visual --editions vanilla,ver1,ver2,ver3,ntsd
target/desktop/lf2-visual run --out target/visual --editions vanilla,ver1,ver2,ver3,ntsd --duels no --crowds 0
```

第一条 `run` 是几秒钟的抽样，第二条是全量，在 8 核 16 线程上约 15 分钟并占满 CPU，适合放到[另一台机器](testing.md#重负载放到另一台机器)。内存随线程数增长，14 个线程时火影忍者版约 10 GB，其余版本不超过 6 GB，不够时用 `--threads` 减少线程。第三条只打闯关，约 1 分钟。产物来自游戏资源，**不得提交**。

- **怎么走到每一帧**：每局从正常开场开始，只发送按键。人物第一次摆出某个姿势时，就从那里试遍该帧列出的指令和该状态能做的动作，新出现的姿势再接着试。每个角色会遇到全部对手，另有远距离、背对、残血、抓着人、被抓、逐件武器和合体的场景，再加多局八名电脑混战。平时同一状态的指令只试一次；全部打完后，再对还没打通的指令逐个姿势补试。用「防」翻滚或挡招之后，引擎会把这次「防」当成连招的开头留着，再按「防」只会清掉它，下一次连招就不算数，所以这时先点一下别的方向键再出招。
- **闯关**：剧情人物、人质、对白牌和首领出场只在关卡里有，所以每一关也从头打到尾。主角由电脑操作，体力始终补满；清完敌人后工具按方向键走向下一小节，一小节拖过 1500 帧就让剩下的敌人退场，免得一直打不完。
- **核对什么**：把录下的绘制命令与按原版公式另行算出的清单逐条比较，包括贴图、取图矩形、坐标、翻转和先后顺序。公式写在 [expect.rs](../crates/lf2-visual/src/expect.rs)，不经过被检查的渲染代码。再检查画面本身，并抽样比较软件光栅与 GPU。

| 文件 | 内容 |
| --- | --- |
| `summary.json` | 局数、逻辑帧数、见到的帧数，每类发现的数目（`findings`）和其中不是一闪而过的数目（`lasting`），中途出错的局，以及 `unfinished`：时限内没有打完的关卡停在第几小节。生存关没有尽头，总在其中 |
| `findings.json` | 每类发现按对象与帧汇总：次数、最严重的一次、持续多久，以及持续最久那一次的场景、按键、指令、逻辑帧和槽位。字段见下 |
| `coverage.json` | 每个对象定义了多少帧、见到多少、哪些没见到。`open` 是数据里有路可走却没走到的帧；注明「当帧就过去」的是 `wait: 0` 的起手帧，按规则本来就画不出来，不算漏。基本动作由引擎切换，不在 `open` 里，要看 `missing` 中小于 235 的编号 |
| `moves.json` | 没能触发的指令。目标帧的 `wait` 是 0 时，看到它的下一帧就算触发了；它的 `next` 是 999 时，看到人物马上回到站立或空中的帧就算。`target_seen` 表示目标帧已从别处走到 |
| `reached.json` | 人物走到过的姿势（角色、帧、抓着人或被抓、是否离地）、每个姿势接着到了哪一帧，以及打成功的指令和对手掉的体力，各带一处可以重放的位置。供[起手方式](#起手方式)的核对使用 |
| `frames.json` | 每帧第一次出现的位置和画面指纹 `look`。`covered` 表示每次都被别的画面盖住大半，总览图里看不清 |
| `sheets/` | 每帧一格的总览图，画面取自实战，优先选没有被盖住的。标签是帧号与状态，`/2` 表示缩小一半 |

`run` 的 `--known` 接受以前的 `frames.json`，画面指纹相同的帧不再放进总览图。同一次运行里，后面的版本也会跳过前面版本已有的画面，改动之后只需看有变化的部分。

`findings.json` 里与持续时间有关的字段：

- `lasts`：连续出现的最多帧数。没有画面的几类合在一起算，中途换了帧也算同一次，所以「人消失 19 帧」不会拆成三段。`Jump` 算到画面回到原处为止；一去不回的是姿势本来就变了，数值会很大。一段试完时还没结束的，只记到试完为止，实际可能更久。
- `recurs`：64 帧里最多有几帧出现，用来找出反复闪烁的。
- `brief`：`lasts` 不超过 3 且 `recurs` 不超过 6，也就是不到十分之一秒、又不反复。只有这种可以不看图。
- `site.command`：当时让人物做什么。`P1 7:0 D>A` 是玩家 1 的 7 号人物在 0 帧按「防前攻」；`site.tick` 是最后一帧，往前数 `lasts` 帧就是开头。

照抄一条发现里的字段就能重放那一段。`--size 0` 画整个屏幕，`--follow yes` 让镜头跟着 `--slot` 的对象，它在镜头外时要用。输出里还有每个对象的位置：

```bash
target/desktop/lf2-visual show --scene 'ntsd p1=37 p2=36' --script '0:1R+,0:1A+,1:1A-' --from 50 --to 70 --every 2 --slot 50 --size 200 --out target/visual/show.png
```

按键写作 `逻辑帧:玩家 键 +/-`，不带空格，例如 `3:1A+` 是玩家 1 在第 3 帧按下攻击。`U N L R` 是上下左右，`A J D` 是攻击、跳、防御。

### 哪些发现是真问题

| 类别 | 怎么看 |
| --- | --- |
| `Mismatch`、`Gpu`、`NoSheet` | 移植版或资源包的错误，应当为零 |
| `Grip`、`Catch` | 手持物或被抓者离开了该在的位置。应当为零，招式在同一帧里又挪动了持有者时会有零星几条，只差几个像素 |
| `NoCell`、`Undefined`、`Blank`、`ShadowOnly` | 没有画面。多数是数据如此，用来隐身或结束特效；`brief` 不是 `true` 的都要重放，对照数据和原图 |
| `Block`、`Spill`、`Outside`、`Feet` | 原图的格子没有抠空、画过了界、比图大或脚离地。取图矩形由 `Mismatch` 保证，这几类说的是素材本身 |
| `Jump`、`Teleport` | 画面或位置突然移动。瞬移招式和被击飞属于正常；`Jump` 过后不久又跳回来的，多半是中间几帧的中心点写错了 |
| `Departure(…)` | 移植版有意与原版不同的地方，列出来供查阅 |

[真实资源测试](testing.md#真实资源测试)每版跑四局八名电脑的混战和一个关卡，要求 `Mismatch` 与 `Gpu` 为零，改渲染时能立刻发现画错。

没有核对的内容：文字、血条、背景与声音。要确认「原版到底怎么画」，用[绘制对照](original-parity.md#绘制对照)。

## 闯关

用高伤害、范围攻击或护甲角色试跑。角色编号按版本分别解析，强度取决于关卡与操作策略。下面的命令从原版第一关连续运行，第二条单测生存的百波循环。

```bash
node tools/qa_stage.cjs --edition vanilla --fighters 52 --seeds 1,2,3 --assisted --require-clear
node tools/qa_stage.cjs --edition vanilla --fighters 52 --start 50 --seeds 6 --difficulty 2 --budget 300000 --assisted --require-clear
node tools/qa_stage.cjs --edition ver3 --fighters 52 --start 20 --seeds 1,3 --budget 90000 --assisted --stop-after 1 --require-clear
node tools/qa_stage_music.cjs
```

| 参数 | 含义 |
| --- | --- |
| `--assisted` | 受伤后按 F7（体力与魔力回满），不会阵亡。省略时记录无辅助结果 |
| `--difficulty` | 1 为普通，2 为简单 |
| `--start` | 内部小关编号，如 20 表示第三大关起点 |
| `--stall 10000` | 同一阶段停留超过这么多帧就以 `stalled` 结束，默认不启用 |
| `--allies 8,2` | 一到三名电脑依次坐在玩家后面的座位，与选人界面选电脑相同 |
| `--stop-after 1` | 观察到一次小关迁移后停止。分段和完整剧情分开统计 |
| `--audit` | 结果附带整局的对象池水位与异常审计 |
| `--require-clear` | 未达到设定的通关、分段或生存目标时返回非零退出码 |

`--assisted` 的结果不代表普通对局。它不开 F6：有些敌人的光束要等魔力耗尽才停，无限魔力会让这种关卡永远打不完。

主线由引擎 AI 和普通键位操作推进，过关流程与[原版一致](original-parity.md#关卡的进程)：

- 清空一小关后要走出右边，夹具会替玩家按住右键，被挡住时跳跃、绕行。一大关结束时再按一次键。
- 僵持约 1000 帧后，夹具从引擎 AI 手里接过角色。AI 不打躺着的目标，也够不到藏在空中的，夹具会轮换出拳、招式、跑步攻击和跳跃攻击。
- `enemySample` 列出场上仍然存在的全部敌方人物，体力为 0 的也在内，因为决定推进的是「存在」。
- 状态 `finale` 只用于 ver3，1-1、2-1、3-1 的最后一小节都是这样：最后由一个体力为 0 的人物打倒所有玩家并给出成绩，这就是正常结局。

`stalled` 只说明停留得久。看 `enemySample` 里的体力有没有变化，区分「还在打」和「打不到」。仅看到敌人数量归零也不足以证明过关，需保留阶段迁移与终局记录。

原版有些情形会让一关永远打不完，移植版给它们加了上限。一局停满下面的帧数才过关或判负，说明碰到了其中一条：

| 情形 | 帧数 | 到点后 | 常量 | 用例 |
| --- | --- | --- | --- | --- |
| 尸体落不了地，或一直被抓着 | 1500 | 当作已经倒地，小节照常推进 | `STUCK_CORPSE_TICKS` | `stuck_corpse` |
| 没有体力的敌人停在界外 | 450 | 同上 | `OUT_OF_REACH_TICKS` | `out_of_reach` |
| 剩下的敌人谁都打不到 | 1500 | 当作被击倒，小节照常推进 | `UNTOUCHABLE_TICKS` | `untouchable` |
| 被 F9 清零体力的敌人一直不倒 | 900 | 站定后倒下，小节照常推进 | `SWEPT_TICKS` | `after_f9` |
| 出口开着，只差电脑队友 | 900 | 不再等电脑队友，进入下一关 | `LATE_COMPUTER_TICKS` | `stage_flow` |
| 真人都倒下后没有任何人受伤 | 3000 | 判负，这一局结束 | `IDLE_COMPUTER_TICKS` | `stage_flow` |

理由和数字的来历见[关卡推进](original-parity.md#关卡推进)与[电脑队友拖住关卡](original-parity.md#电脑队友拖住关卡)。

表里只收让一关过关或判负的上限。单个人物停在等落地的动作里，包括摔倒的 180 至 191 帧，满 60 帧会照常落地，见[已经在地上的人不会一直等落地](original-parity.md#已经在地上的人不会一直等落地)。

普查的单人闯关一直给玩家回血，打不过的仗会一直打下去，停住的局因此大多不是卡关。先去掉 `--assisted`、把 `--stall` 和 `--budget` 放宽，再重放一次：`3c19ad5` 上单人 639 局停住 148 局，不回血、放宽到 60000 帧重放，138 局都分出胜负，只剩 10 局需要看。

步骤 `alone` 直接让每个角色不回血，把每个大关都打一遍，那里停住的局应当逐局看。例如忍者版的犬冢牙欠着蓝时曾经一直打转，`f0a95d5` 上三个种子的普查里，不回血的 195 局有 23 局这样，21 局从第五大关打起；回血的 156 局有 8 局。

带 `--allies` 时结果多出两个字段，都是整局最长的一次：`late` 是出口开着、只差电脑队友的帧数，`idle` 是真人倒下后没有任何人受伤的帧数。它们到了[上限](original-parity.md#电脑队友拖住关卡)就会过关或判负，数值等于上限的局值得看一眼。

2xPlus 音乐盒的说明对象会循环，专用脚本分别验证等待和按一次 F9 后走出去。F9 清场不计战斗胜利。测试输出只在本机保留，向公开仓库提交时仅附脱敏统计。

### 带电脑队友

```bash
node tools/qa_stage.cjs --edition vanilla --fighters 30 --allies 52,51,50 --seeds 1,2,3 --stall 20000
python tools/qa_sweep.py dist "$run/team" --steps team,repeat --seeds 1,2,3
```

普查的队伍写在 [qa_sweep.py](../tools/qa_sweep.py) 的 `TEAMS`，每版五支：一名队友、能合体的一对加治疗者、会变身或分身的一组、弱玩家配强队友、强玩家配弱队友。每支队伍不带辅助，从第一大关和另一个轮到的大关各打到底，再带辅助打一遍。不带辅助时玩家会倒下，之后由电脑接着打；带辅助时倒下的是电脑，F7 不治它们，这与原版一致。

- 迁移记录里的 `down` 是玩家已倒下的帧数，`standing` 是还站着的电脑数，`exit` 是出口打开了多久。
- `boards` 是每次战绩榜出现时全队的成绩。`id` 为空且 `fused` 为真的队友正与别人合体，战绩榜上没有他的一行，与原版一致。
- `heldBoard` 是战绩榜挂着而仗还在打的帧数。全员倒下后，刚被打倒的敌人加入己方并站起来，就会这样，原版也没有把计数清零。
- 汇总只把没有战绩榜、座位没有成绩和数值越界列为问题。停住的队伍要看还站着谁：玩家倒下后只剩电脑时，躺着的和体力为 0 的敌人没有人会去打，夹具也帮不上忙。

## 流畅度压测

[lf2-stress](../crates/lf2-stress/src/main.rs) 给每个角色的沙包招式、各大关、生存和 8 人混战逐帧计时，把耗时分到模拟、光栅、贴图与音效解码、混音、状态 JSON 和帧缓冲拷贝。网页默认由音频线程混音、由 GPU 绘制，压测量的是主线程混音和软件光栅，这两项对应的是[降级后的路径](rendering.md#选择与降级)。它只在引擎外面计时，画面与伤害是否正确由上面的回归负责。

同一份计划写死了站位、按键和随机种子，可以交给不同构建反复运行，再放进同一份报告比较。

```bash
run=target/stress && mkdir -p "$run"
python tools/build_engine.py --release --qa
python tools/qa_moves.py dist "$run/matrix.json"
cargo build --release -p lf2-stress
cargo build --profile desktop -p lf2-stress
target/release/lf2-stress plan --matrix "$run/matrix.json" --out "$run/plan.json" --stage-ticks 400 --brawl-ticks 600
target/release/lf2-stress run --plan "$run/plan.json" --out "$run/native-release" --label "原生 release" --threads 8
target/desktop/lf2-stress run --plan "$run/plan.json" --out "$run/native-desktop" --label "原生 desktop" --threads 8
node tools/stress_wasm.cjs --plan "$run/plan.json" --out "$run/wasm" --label "Wasm" --threads 8
target/release/lf2-stress report --plan "$run/plan.json" --out "$run/report.md" "$run/native-release" "$run/native-desktop" "$run/wasm"
target/release/lf2-stress census --out "$run/census.jsonl"
```

| 参数 | 含义 |
| --- | --- |
| `plan --stride N` | 每 N 个招式取一个，用于几十秒的抽样。`--editions` 限定版本，`--seeds` 增加关卡与混战的随机种子数 |
| `run --threads N` | 并行数，默认占满全部逻辑核。超过物理核数时单帧耗时会虚高，用来判断快慢时不要超过物理核数 |
| `run --cases 3,17 --repeat 5` | 只跑指定用例并重复，配合 `--threads 1` 复核排名靠前的结果和波动 |
| `report --top N` | 每张排名表的行数 |
| `stress_wasm.cjs --hz N` | 改为按网页真实循环计时，见下文。`--loader` 指定配套的 `web/lf2_loader.js` |

- 每个用例都从空的贴图与音效缓存开始，等同刚打开页面。每个逻辑帧渲染两次，两次之差就是首次解码贴图的代价，排名里的“热身后”已扣除它。开局第一帧属于加载画面，单独统计。
- “最重显示帧”是带有逻辑步进的那一帧。“每逻辑帧 CPU”假设每次屏幕刷新都完整重绘，按 60 Hz 和 144 Hz 分别折算，是没有跳过重复画面时的上限。
- Wasm 端看不到光栅拆分、解码的文件名和冻结对象，对应栏目留空，两次渲染相差 0.3 毫秒以上才算贴图解码，出现新音效的逻辑帧整帧计入音效解码。它不含浏览器把画面贴到屏幕的开销，这一项用 `ego-browser` 打开真实页面测量。
- 上面的方式每个逻辑帧都强制重绘，只能看出单帧成本。`--hz 60` 或 `--hz 144` 改用网页的加载器逐个显示帧驱动引擎，由引擎决定何时步进、重绘和解码，因此能反映跳过重复画面和开局预先解码的效果。超时的显示帧会像垂直同步那样推迟下一帧。结果汇总打印在终端并写入 `run.json`：主线程每秒占用、每秒送出的画面数、显示帧耗时、错过的刷新次数、开局等待与其中最长的停顿。它不播放声音，也不计浏览器合成画面的时间，`report` 不读取这种结果。
- `census` 逐个解码所有贴图和音效，找出单个文件的最大停顿。`bytes` 是解压后的大小，资源压缩前后的报告可以直接对照；`packed` 是文件本身的大小。耗时包含解压。

全量计划约一万个用例，8 个物理核上每种构建需要 8 至 20 分钟，适合放到空闲的机器上。在那台机器上克隆仓库并安装 [README](../README.md#安装) 列出的工具链后，用下面的命令传送资源。服务只提供一个带随机口令的压缩包，对方取走或超时后自动关闭并删除临时文件。

```bash
python tools/stress_host.py serve --bind 本机局域网地址 --client 压测机地址
python tools/stress_host.py fetch 上一条命令打印的地址 上一条命令打印的校验值
```

第一条在有资源的机器上运行，第二条在压测机上运行。压测机装有接管局域网流量的虚拟网卡时，用 `--source 压测机地址` 指定真实网卡。压测输出含角色与招式名称，只在本机保留，公开时仅附脱敏统计。

## 黄金哈希

`crates/lf2-golden` 让合成角色在五版规则下跑固定的对战、闯关、生存和混战场景，另渲染一组固定画面，并让 Lua 脚本输出遍历顺序、文本、数学函数和燃料消耗，把摘要与 `crates/lf2-golden/golden/*.txt` 比对。全程不需要游戏资源，用来发现引擎改动带来的意外变化，以及原生与 Wasm 之间的差异。

```bash
cargo test -p lf2-golden --locked
python tools/build_engine.py --release --qa --no-web && node tools/qa_golden.cjs
cargo test -p lf2-golden --locked --test real_assets -- --ignored --nocapture
```

第一条在原生环境比对，第二条让 QA Wasm 跑同一批场景。第三条改用本机 `dist/` 的真实数据，哪一版的数据文件与录制时不同就跳过哪一版，并打印 `SKIPPED[dist]`，此时测试仍显示通过，要[看清有没有跳过](testing.md#真实资源测试)。

每行依次是场景名、帧号和各项摘要。失败信息会指出每个场景第一处不一致的帧号，以及变化的是哪一项：

| 摘要 | 内容 |
| --- | --- |
| `trace` | 从开局起逐帧累计的音效、事件、录像输入和 `state_hash64` |
| `hash64` | 当帧的 `WorldState::state_hash64`，覆盖全部影响后续模拟的状态，回滚联机用它对账 |
| `world` | 对象池以外的全部状态，含两个随机数发生器 |
| `live` | 在场对象的全部字段 |
| `residue` | 空槽位里的残留数据和对象池的临时列表 |
| `pixels` | 软件渲染的整张画面 |
| `lua/` 开头的场景 | 每一项是同名脚本表达式的结果，见 `crates/lf2-golden/src/lua.rs`。原生与 Wasm 不一致，说明沙箱里还有[随平台变化的功能](online.md#脚本的结果由什么决定) |

画面不一致时，用 `LF2_GOLDEN_DUMP=<目录> cargo test -p lf2-golden --test golden frames` 导出 BMP，在改动前后各导出一次再对照。

同一批场景还用来核对联机回滚，用例在 `crates/lf2-golden/tests/rollback_state.rs`，五个版本都跑，并各加几局有其余四个版本的客方角色参加的对战、合体、闯关和生存：

- 每 8 帧做一次最深的回滚，每一帧都会被重放。恢复后的状态必须与整体克隆逐字段相同，空槽位里的残留也算在内，因为引擎会读其中一部分。
- 每帧打乱 `state_hash64` 不覆盖的内容，战局、音效和事件必须不变。某个字段既不进哈希又影响了战局时，这里会失败，前提是场景用到了它。空槽位的 13 个哈希字段中，这批场景只用到 `click_attack` 和 `click_jump`，其余靠阅读代码确认，见 `hash_vacant_slot`。弗里森合体期间，哈希还包含搭档空槽位里的 `owner`，分离后搭档的伤害与击杀仍按它统计。

`WorldState` 新增字段后，`WorldState::copy_from`（快照）和 `crates/lf2-gameplay/src/digest.rs`（哈希与上表各项摘要）在补上它之前都无法编译。它内部的结构新增字段时只有后者需要补。只交给画面和声音、模拟不再读回的字段在 `digest.rs` 中标 `#[output]`。

### 何时可以重新生成

只有改动本来就要改变模拟结果或画面时才能重新生成，例如修复规则错误、调整渲染效果、改动场景自身。重构、性能优化、升级依赖或工具链不应改变任何一行，出现差异先当作缺陷排查。只有 `residue` 变化说明对局结果没变，仍要弄清原因。原生与 Wasm 不一致时一律不得重新生成。

```bash
LF2_BLESS=1 cargo test -p lf2-golden --locked
LF2_BLESS=1 cargo test -p lf2-golden --locked --test real_assets -- --ignored
```

黄金文件与引起变化的代码放在同一个提交。两个分支都改了黄金文件时，由后合并的一方在合入 `main` 后重新生成，不要手工拼接冲突。PR 的实现方案或测试结果中要写清：

- 哪项改动导致变化，为什么这是预期的结果。
- 哪些场景、哪几项摘要变了，从第几帧开始，没有变化的场景是否也符合预期。
- 重新生成后原生与 Wasm 是否仍然一致。画面有变化时附上改动前后的对照结论。

## 跨版本对局

别的版本的角色作为客方参加时，他们做什么按自己版本的规则和编号，这一场本身按正在玩的版本。用例在 `crates/lf2-golden/tests/` 的 `crossover.rs`、`victims.rs` 和 `guest_stages.rs`，不生成黄金文件：

```bash
cargo test -p lf2-golden --locked --test crossover --test victims --test guest_stages
cargo test -p lf2-golden --release --locked --test crossover --test victims --test guest_stages --test rollback_state -- --ignored real_
```

第一条用合成数据，不需要游戏资源。第二条用本机 `dist/` 的真实数据，把五个版本两两组合，核对下面主要的一项、最深的回滚、[闯关和生存](#客方角色闯关和打生存)，以及两边的全部角色轮流交手时没有人停在自己没有的帧里。

主要的一项让同一局打两遍，一遍在角色自己的版本里，一遍全员到另一个版本作客，20 种组合逐帧比较音效、事件和随机数，每 10 帧比较对象的全部字段。两边必须相同，场上也不能出现主方的对象。从天而降的武器属于主方，比较前清掉。其余几项检查合体、冰球、变身、分身和电脑的判断在两个版本之间怎样处理。

玩法层新写规则时，先分清编号是谁的：

| 规则 | 用什么 |
| --- | --- |
| 对象自己引用别的对象，例如 `opoint`、变身、`hit_Fa` 的火焰和冰柱 | `db.resolve_ref(来源的 file_idx, 原编号)` |
| 只在某个版本成立的规则 | `db.home_edition(file_idx)`、`db.home_ruleset(file_idx)` 或 `db.traits(file_idx)`，编号比 `original_id` |
| 所有版本通用、按编号识别的对象 | `original_id` |
| 属于这一场的规则，例如天降武器、关卡、招募兵、混战兵种 | `db.edition` 和 `id`，客方的 `id` 不会与它们相同 |
| 一个客方角色算不算主角，例如闯关里的电脑队友是否全力以赴 | 能不能在选人界面选到，即 `db.roster` 里有没有，见 `ai.rs` 的 `is_hero` |
| 存进状态的编号，例如 `uid`、`transformed_to_id` | `id`，用 `file_by_id` 取回 |

### 打中别的版本的角色

攻击会按编号指定受害者的帧，同一个编号在两个版本里却常常是两回事：396 在火影版是被抓住，在凯特版是着火。凡是由别人决定的帧，都要经过 `crates/lf2-gameplay/src/pose.rs` 的 `Pose`，不要直接写 `frame_id1`。它按攻击方的版本理解这个编号，再在受害者自己的帧里找意思相同的一个。双方版本相同时，帧号总是原样使用。

| 攻击方版本里的帧 | 意思 | 别的版本的受害者 |
| --- | --- | --- |
| 130–144、180–191、203–206、212、215、219–231 | 被抓、倒下、着火、硬直等，各版本都一样 | 同一帧 |
| 原版和凯特版的 200–202 | 冰冻 | 有冰冻帧的用 200；火影角色在 220 停 96 拍，期间算作冰冻，按键无效 |
| 凯特版的 393–398 | 另一种着火 | 凯特角色用同一帧，其余用 203 |
| 火影版的 200、201 | 抽走 45 点蓝 | 220，直接扣蓝 |
| 火影版的 390、391 | 点穴，抽走 500 点蓝 | 220，直接扣蓝 |
| 火影版的 396 | 被抓 | 130 |
| 火影版的 397–399 | 消失 | 离场；有玩家的角色留下，与原来的规则相同 |

表里没有的编号，或者受害者没有对应的帧，抓取就按普通命中处理；已经被抓住的人保持原来的帧，被投掷时用 180。

火影版 417 号树的抓取是例外：它抓住人只是为了让人进入 17 帧跳出树外，别的版本没有这个动作，留在被抓的姿势里就会每拍被重新抓住。所以火影版的抓取如果第一帧就指定了受害者没有的动作，对他完全不起作用，树对他只是一堵墙。

火影角色没有冰冻帧，冰冻用 220 帧加一个负的 `wait_counter` 表示，数到 0 就解冻。同版本对局里它从不为负，所以不用另加字段，快照和摘要也已经包含它。判断一个人是否冻住要用 `Object::state_in` 或 `is_frozen_in`，不能只看帧的 `state`。

借来的只有姿势，结果要和别的版本的冰冻一样：

- 冻住就是不能动。火影角色的 220 帧大多写着按键出招，用来从硬直里脱身，召唤出来的 39 号沙怪还写着停在原地的速度。原版的冰冻帧没有按键，冻结实的那一帧也没有速度，所以冻住时当前帧的按键、连招和速度都不算，要读这几项就用 `Object::frame_in_control`。凯特版的 7、9、34、51、52 号在自己的冰冻帧里写了脱身的按键，那是他们的本领，照旧有效。
- 冰结成的头 3 拍再挨一击，与没冻住时相同，所以同一拍挨两记冰冻仍是冻住，不会倒地。冻结实以后挨一击就碎冰倒地，见 `is_solid_in`。最后 2 拍冰自己碎开，这时已经打不中他，见 `breaks_out`。原版这三段各有一帧，只有中间一帧的状态是 13。
- 别人把他放进 220 帧时要用 `put_into`，它会清掉负的计数器。喝东西时瓶子碎了，或者冻住后被抓走，计数器都还是负的，不清掉的话一记轻拳就会变成冰冻。

`victims.rs` 的 `real_ninjas_cannot_leave_the_ice` 把选人界面里每个能冻住的火影角色冻住，逐一试单键、四个方向和全部连招，每一拍都要与什么也不按时相同。合成数据的 `a_second_blow_finds_the_same_ice_on_everybody` 在冻住后的每一拍补一击，拿原版角色对照。

画面上的冰由 [ice.rs](../crates/lf2-app/src/ice.rs) 画，取自原版或凯特版里强盗和丹尼斯的冰冻贴图：两人都没挡住的地方颜色相同，只挡住一个的地方用另一个的。它按同样的 220 帧和负的 `wait_counter` 认人，头 3 拍和最后 2 拍画四散的冰片，其余画冰块。改这个约定时两边一起改，`cargo test -p lf2-app --release --test ice -- --ignored` 让每个火影角色各挨一发冰球，核对画冰的拍数。

### 火影版的隐藏判定框

火影版的角色大多有两个 `bdy`，第二个在画面下方 80000 像素处。许多抓取、飞行物和阻挡墙的 `itr` 只写在那里，为的是只打角色，不碰别的物件。别的版本的角色没有这个框，这些招式会直接穿过去，所以 `crates/lf2-gameplay/src/hidden_body.rs` 在判定时替他们补一个：

- 只有火影版的攻击找得到它。没有火影版参加、火影打火影、别的版本打任何人时，判定不变。
- 站、走、跑、攻击、跳、冲、防御、喝东西和被抓住时有；破防、受伤、倒下、躺地、着火等时候没有。这是按火影版各状态的帧带不带这个框定的。
- 自己的框不在画面里的帧也没有，否则会打中凯特版里藏起来的角色。
- 位置和大小取火影版最常见的一种，相对帧中心，随角色移动和转身。
- 它只由已加载的数据和当前的帧决定，不进快照，也不影响摘要。

粗筛 `broadphase.rs` 和命中 `attack.rs` 两处都要认它，只改一处就打不中。火影版用来追打倒地者的 `itr` 在 30000 像素处，没有补，别的版本的角色躺地时这几招打不到。

`victims.rs` 的 `real_moves_for_hidden_bodies_work_on_everybody` 让同一招、同一个物件在同样的距离分别打火影角色和四个版本的戴维斯，掉血和被抓住的拍数必须相同。新加角色时不要拿自带挡格 `itr` 的人当受害者，例如凯特版的 1 号，结果会不同。

### 客方角色闯关和打生存

关卡、敌人、Boss、招募兵和天降物都是主方的，客方角色只当玩家和电脑队友。`guest_stages.rs` 让两名真人和两名电脑从开局打到通关，四个人来自不同的版本：

- 每个小节清场后都要有人上场或进入下一处，4000 拍没有动静就算卡住。
- 每一拍检查四个人都在、仍是客方角色、没有停在自己没有的帧里，敌人里没有客方角色。鲁道夫这类角色抓住玩家后会变成对方的样子，按 `transformed_to_id` 排除。
- 换关后所有人回到左侧，倒下的人站起来，过大关时恢复成开局选的角色并补满血。
- 生存每到新的一波，倒下的人站起来。
- 全员倒下算输，结算后返回菜单。
- 每 32 帧做一次最深的回滚，逐字段比较。每一帧都重放的对局在 `rollback_state` 里。

合成数据只有几个小节，真实数据的 `real_guests_play_the_stages_to_the_end` 用 20 种版本组合走完全部关卡，并打到生存第 12 波。用例里的玩家不会解机关，敌人由用例定时击倒，场景物件隔次移走，所以它只证明流程走得通，不说明难度是否合适。

关卡里掉下来的武器也是主方的。`guest_stages.rs` 让客方角色捡起、挥动、扔出从天而降的武器，合成数据里伤害要和主方角色一样，真实数据用原版和凯特版的全部角色在火影版里试 100、101、120、121、124、150、151 号。

### 没有喝的动作的角色

牛奶和啤酒在原版和凯特版里要用 55–58 帧喝，状态是 17。火影版里没有东西可喝，角色大多没有 55 帧，有的话多半是别的招式。他们作客时拿着饮料按攻击，就站在原地喝，喝到的和别人一样多，按防御停下，被打也会停。做法与冰冻类似：站立的 0 帧加一个比冰冻更低的 `wait_counter`，见 `pose.rs` 的 `drinks_in`。两者的范围不能重叠，瓶子碎了以后计数器会接着往上数，所以挨打进入 220 帧时也要清掉它，否则会被当成冻住。`state_in` 这时返回 17，电脑也靠它知道自己正在喝。
