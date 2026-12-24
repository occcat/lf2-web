# 与原版逐帧对拍

把原版 2.0a 的战斗循环从本机的反编译代码编译成 Wasm，让它与移植版在同样的摆位下各跑一遍，逐帧比较每个对象，报告第一处分歧。适合回答「原版在这一帧到底怎么做」，不适合当作日常回归：日常回归用[黄金哈希](gameplay-tests.md#黄金哈希)。

反编译代码、由它编译出的产物、场景的逐帧记录和数据映像都来自游戏，**只留在本机，不得提交**。仓库里只有自己写的驱动与比较代码。

## 构建与运行

需要本机的 `LF2-decomp/` 与 `dist/`、LLVM 的 `clang`（macOS 上 `brew install llvm`，系统自带的不含 wasm32 后端）、Rust 工具链和 Node。下面的 `<目录>` 放在仓库之外，五个版本全部跑完约占 2 GB。

```bash
python3 tools/original_parity/build.py <LF2-decomp> <目录>
```

```bash
python3 tools/qa_moves.py dist <目录>/matrix.json
```

```bash
python3 tools/original_parity/scenes.py <目录>/matrix.json <目录>
```

```bash
cargo run --release -p lf2-gameplay --example original_parity -- export <目录> vanilla
```

```bash
node tools/original_parity/run.cjs <目录>/original.wasm <目录> vanilla
```

```bash
cargo run --release -p lf2-gameplay --example original_parity -- compare <目录> vanilla
```

| 步骤 | 产物 |
| --- | --- |
| `build.py` | `original.wasm`，原版的战斗循环 |
| `scenes.py` | `<版本>.scenes`，每行一个场景：初始对象、改写的字段、按键。招式取自 `qa_moves.py` 的矩阵，每招四种摆位，各 200 帧 |
| `export` | `<版本>.image`，移植版解析出的数据按原版的内存布局写出，附随机数表 |
| `run.cjs` | `<版本>.trace`，原版每帧的全部对象 |
| `compare` | `<版本>.tsv`，每个场景的第一处分歧，以及首次命中、伤害、招式长度、对象数两边各是多少 |

最后三步可以一次写多个版本。查看某个场景两边每帧的状态：

```bash
cargo run --release -p lf2-gameplay --example original_parity -- show <目录> vanilla 51:249:near
```

场景名是「角色编号:起始帧:摆位」。`.scenes` 是文本，可以手写一行来摆自己的场景，格式见 `scenes.py` 开头。

### 先确认起始帧

场景可以把角色放在任意一帧，包括对局里不会出现的帧。**从摆位得出「某招失效」之前，先确认玩家真的会从这一帧开始**：

```bash
cargo run --release -p lf2-gameplay --example original_parity -- reach ntsd 6:121 6:232 6:240
```

| 输出 | 含义 |
| --- | --- |
| `standing 0 -[defend+up+attack]-> 240` | 能切入，后面是从站立到这一帧的按键 |
| 末尾带 `(only by next)` | 对局会经过，但只由前一帧的 `next` 走到。摆位等于从外部切入，首帧的计时与对局不同，应改从更早的帧开始 |
| `never reached` | 没有按键、`next`、抓取或命中通向它，摆位的结果与对局无关 |

`compare` 会列出起始帧属于后两种的场景，`.tsv` 的 `start` 列也有标注。检查只看数据里的指向，不看蓝量、状态和时机，所以「走不到」是确定的，「能走到」还要用真实按键复核。

两种误判都发生过：NTSD 6 号的 121 帧没有任何入口，直接摆上去按前加攻击，会得出「投掷失效」；它的抓取投掷其实是防+上+攻，由 `next` 走到投掷帧 232，一直有效。

### 防止退步的用例

`original_parity` 示例自带一个 `#[ignore]` 用例，核对每个版本与原版完全一致的场景数没有减少。把 `<目录>` 里的 `<版本>.scenes` 与 `<版本>.trace` 放进 `LF2_ORACLE_DIR/original-parity/` 后运行：

```bash
LF2_ORACLE_DIR=/绝对路径/对照目录 cargo test -p lf2-gameplay --release --locked --example original_parity -- --ignored
```

没有设置 `LF2_ORACLE_DIR` 时跳过，设置了但缺文件时失败。让移植版更接近原版的改动会使一致的场景变多，请同时调高 [main.rs](../crates/lf2-gameplay/examples/original_parity/main.rs) 里的数字。数据解析有改动时要从 `export` 起重新生成记录。

## 三条时序规则

下面三条对所有招式生效，决定每一招在第几帧命中、射程多远、生成几个对象。早期版本曾有意偏离，现已全部恢复原版。改动它们会让大量招式变样，黄金哈希也会全部变化。

| 规则 | 原版函数 | 移植版 |
| --- | --- | --- |
| 从外部切入一帧时（按键、命中、抓取、被生成），切入的那一帧计入 `wait`。因此首帧带的 `opoint` 不触发，`wait: 0` 的首帧当帧就过去。由 `next` 走到的帧不受影响 | `0x0040D960` | `entity.rs` |
| `opoint` 生成的对象，槽位排在父对象后面时当帧就开始运行 | `0x0041BC90` | `world.rs` 的 `step_loop_3` |
| 角色处于命中停顿时不触发 `opoint`，打人和挨打都算。飞行物和武器不受限制 | `0x0041BC90` | 同上 |

`cargo test -p lf2-gameplay --locked --test original_timing` 用合成数据逐条固定，不需要资源。自己写测试数据时，不要让角色直接从带 `opoint` 的帧起手，先经过一个 `wait: 0` 的空帧。

## 比较什么

逐帧比较：对象是否存在、编号、帧号、位置、速度、血量、蓝量、硬直、倒地值、破防值、无敌时间、朝向和队伍。首处分歧按这个顺序取最能说明问题的一项。

等待计数与随机数位置单独记录，不算分歧：前者若有影响，下一帧就会表现为帧号不同，后者会表现为别的随机结果。浮点数允许 `1e-9` 的相对误差，因为原版用 x87 的 80 位寄存器计算，除法的末位可能不同。

## 哪些结论可信

**按反编译代码原样执行的 34 个函数**：主循环、走帧、物理、碰撞判定、命中结算、出招判定、抓投、持械、生成对象、追踪弹、瞬移、合体、场地边界、随机数。这些范围内的帧号、位置、伤害和生成时机可以当作原版行为。

**替换为空的 44 个函数**，涉及它们的结论不可信：

| 范围 | 后果 |
| --- | --- |
| 电脑 AI | 没有按键的角色一直不动。分身、召唤出的人物从它们该自己行动的那一帧起就会不同 |
| 绘制、声音、菜单、录像、网络、功能键 | 不影响战斗状态 |
| 关卡刷怪 | 只能对拍对战场景 |

**输入相同、因此不受检验的部分**：两边用同一份解析结果，对拍发现不了数据解析的错误。

**补回的信息**。反编译丢失了一些操作数，`build.py` 逐处补回，补不齐或多出来都会中止：

- 多数能从上下文确定，例如紧跟着写入哪个字段。
- 各处随机数的范围是与移植版逐次对照补回的，**不能反过来证明移植版的随机范围正确**。取随机数的顺序和次数是原版的。
- 三处取自移植版：倒地触地的取整、持械的两个偏移、场地边界的四个常数。

**版本差异**。反编译的是原版 2.0a。凯特大改版和 NTSD 当年可能自带改过的程序，本机没有。它们的对拍结果只能说明「同一份数据放进 2.0a 引擎会怎样」。
