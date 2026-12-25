<div align="center">

<img src="docs/assets/banner.svg" width="100%" alt="LF2 Web · Pure Rust / WebAssembly / 64-Bit" />

**在同一个浏览器标签页或 64 位原生客户端里，畅玩《小朋友齐打交 2》原版、凯特三种模式和 NTSD 2.4。**

[简介](#简介) · [特性](#特性) · [安装](#安装) · [快速上手](#快速上手) · [好友联机](docs/online.md) · [资源准备](docs/resources.md) · [检查改动](#检查改动)

</div>

## 简介

LF2 Web 使用 **100% 纯 Rust** 同源引擎构建，同时支持零外部 C/Emscripten/SDL2 依赖的 WebAssembly（`wasm32-unknown-unknown`）与 64 位原生桌面端（macOS / Windows / Linux）。网页端通过零依赖经典加载器 [web/lf2_loader.js](web/lf2_loader.js) 加载本地资源、传递键盘鼠标输入、用 WebGL2 或 Canvas2D 呈现画面、在音频线程播放音效，并把当前角色、地图和招式显示在画布旁边。

如果你只想试一局，可以从原版第一关开始。要对照不同版本的出招方式，用左侧菜单切换版本，再在右侧招式表中搜索同一名角色。切换时会回到标题画面，当前对局不会保留。

> [!IMPORTANT]
> 这里提供纯 Rust 引擎、网页源码和构建工具。**游戏数据、图片、音乐以及可直接运行的构建包都需要在本地准备。** 完整打包需要五套数据及配套界面位图，开始前请核对[资源清单](docs/resources.md)。已有完整 `dist/` 的用户可以直接跳到[快速上手](#快速上手)。

## 特性

- **100% 纯 Rust 双端同源**。无需 Emscripten、SDL2 或 C/C++ 工具链，标准 `cargo` 即可构建 WebAssembly 与 64 位桌面端。
- **沙箱化 Lua 5.4 脚本与热重载**。内置纯 Rust `piccolo` Lua 沙箱（只读 `_ENV`、10k fuel / 512 KiB 堆上限、72B `EntityVars` / 64B `StageVars` 回滚安全 POD 黑板），支持零 `.dat` 角色/道具/飞行物/闯关定义、五版本 `stage.dat` 无损转译及帧边界秒级热重载（`mods/**/*.lua`、桌面 `notify`、`Module.evalLuaMod` / `Module.hotReloadVfs`）。
- **内容寻址流式角色包与四重安全防线**。通过 `tools/build_pack.py` 生成 `pack.json` 与 `blobs/<sha256>`，桌面端支持 `--mount-pack <URL|DIR>`，网页端支持 `Module.mountRemotePack(manifestUrl)` + IndexedDB `lf2-cas-v1`，挂载前强制执行 POSIX 路径净化、解压前 SHA-256 校验、`Read::take` 防压缩炸弹与非信任 Lua 沙箱预检。
- **好友联机与低延迟回滚对战**。五版支持 2–4 人对战、2 对 2、合作闯关、生存挑战与电脑补位。完整保留现有房间中继与断线重放，并新增纯 Rust `lf2-net` 零本地延迟 GGPO 确定性回滚联机（48 B 八帧冗余数据报、桌面 `--net-host` / `--net-connect` / `--net-relay`、网页 `Module.rollback` WebRTC DataChannel / WebTransport、120/240Hz 子帧视觉插值与 8 ms 音频微淡出）。回滚对战最多 8 人，对方的输入晚到超过 8 帧时停下等待，恢复后接着打。各端必须使用同一版本的引擎。
- **五个入口**。页面默认进入凯特原版模式，也可以用网址参数直接打开指定版本。
- **按差异加载与可选无损压缩**。打包时按内容摘要去重，支持可选 `--compress zstd`（Zstd-19 与一阶差分 Delta-PCM）并自动跳过 `Thumbs.db` 等垃圾文件。切换版本时只卸载或挂载增量差异。
- **随选随查的招式表**。按中文角色名、技能名、英文原名或角色编号搜索。展开角色即可按起手、派生和特定状态查看招式，悬停可核对原始动作名和目标帧。
- **敌方血量**。对战和闯关时，可见敌人头顶显示剩余 HP 与血条。网页状态栏显示横向最近的对手，闯关右上角保留敌方总血量。
- **平滑轮廓**。默认柔化角色和特效的斜向边缘。想看原始像素，可在左侧练习工具中关闭。开关不会改写贴图文件。
- **消除地面色块**。原版地图按 16 位色绘制，换成 24 位显示后，地面贴图可能比纯色底暗几级，露出一块块矩形。原版为狮子山森林、赤柱监狱、长城和皇后岛换过底色，这里照做，五个版本自带的地图因此开关前后画面相同。自制地图默认让纯色底改用贴图边缘的颜色，想看原版画面，可在左侧练习工具中关闭，桌面端用 `--no-ground-blend`。
- **按需重绘与高刷补帧**。游戏逻辑固定每秒 30 帧，默认只在有新画面时重绘，屏幕刷新率更高也不会重复绘制同一帧。在左侧练习工具中打开“高刷补帧”后，会按屏幕刷新率补出两个逻辑帧之间的移动，高刷新率屏幕上更流畅，CPU 占用也更高。桌面端用 `--interpolate`。判定和操作不受影响。
- **GPU 渲染**。默认由显卡绘制并放大画面，全屏和高分屏上像素边缘清晰，画面内容与 CPU 绘制逐像素相同。显卡不可用或出错时自动改用 CPU，对局不中断。可在左侧练习工具中关闭，桌面端用 `--render cpu`。降级规则与排查方法见[渲染路径](docs/rendering.md)。
- **本地练习与调试**。提供第一关和预设对战入口，可恢复体力与魔力，或打开碰撞框观察攻击范围。
- **键盘与低延迟音频**。P1 有三套键位预设。音效在 `AudioWorklet` 的音频线程内混音，主线程只发送播放命令，页面卡顿时声音不会中断。浏览器不支持时自动退回主线程混音，再退回 `ScriptProcessorNode`。支持主音量调节、试音与音频输出设备切换。
- **黄金哈希护栏**。固定的合成对局与画面留有摘要，运行 Rust 测试时逐项比对，用来发现意外的规则或画面变化。全量检查还会核对原生与 Wasm 的结果是否一致。用法见[战斗回归](docs/gameplay-tests.md#黄金哈希)。

## 安装

需要 Git、Rust 工具链（含 `wasm32-unknown-unknown` 目标）、Python 3.10 或更高版本以及支持 WebAssembly 的桌面浏览器。开发检查和可选的联机服务推荐 Node.js 24。可选安装 Binaryen（`wasm-opt`）以进一步压缩 Wasm 体积。

### 1. 获取仓库和 Python 依赖

```bash
git clone https://github.com/occcat/lf2-web.git
cd lf2-web
python3 -m venv .venv
source .venv/bin/activate
python -m pip install -r requirements.txt
```

Windows 用户在命令提示符中用 `py -3.12 -m venv .venv` 创建环境，用 `.venv\Scripts\activate.bat` 激活，再执行上面的安装命令。`imageio-ffmpeg` 用于将本地 WMA 音乐转成浏览器可播放的 MP3，`zstandard` 用于可选的无损资产压缩。

### 2. 编译纯 Rust 引擎

安装标准 Rust 工具链并添加 `wasm32-unknown-unknown` 目标，随后运行统一构建脚本：

```bash
rustup target add wasm32-unknown-unknown
python tools/build_engine.py --release
```

如需同时构建无头/视觉 QA 跑手或 64 位原生桌面端，可追加 `--qa` 与 `--desktop`：

```bash
python tools/build_engine.py --release --qa --desktop
```

编译成功后，`dist/` 中应有 `index.html`、`online.js`、`lf2_kate.js` 和 `lf2_kate.wasm`。单独验证编译可以到此为止。

发布前请安装 [Binaryen](https://github.com/WebAssembly/binaryen) 并确保 `wasm-opt` 在 `PATH` 中，构建脚本会自动用它优化产物。缺少时仍能构建，但脚本会警告产物未经优化。每次构建都会打印 Wasm 的原始大小、gzip 大小和优化情况。桌面端可执行文件位于 `target/desktop/`。

### 3. 打包本地资源

按[目录示例](docs/resources.md)把有权使用的文件放进 `resources/`，或用环境变量 `LF2_RESOURCES` 指定资源根目录。若未单独准备 `resources/vanilla-ui/`，脚本会自动从 `resources/vanilla/lf2.exe` 内存中提取 64 张原版 UI 位图。

```bash
python tools/build_assets.py
```

完成后查看 `dist/asset_report.json`，确认五个版本都有清单，原版 UI 来源、角色数、背景音乐数量和清理统计符合预期。打包会清理旧清单不再引用的缓存，原始文件请留在资源目录中。

## 快速上手

在项目根目录启动本地服务器。Windows 下也可以运行 [start-web.cmd](start-web.cmd)。

```bash
python tools/server.py
```

1. 打开 [本地首页](http://127.0.0.1:18765/)，等画布下方出现角色和地图数量。请通过 HTTP 加载页面，直接双击 HTML 会影响 Wasm 和资源请求。
2. 在左侧 **游戏版本** 选择 **官方原版**，再从 **快速开始** 点击 **原版闯关第一关**。状态栏显示 `Lion Forest` 时即可操作。
3. 单击画布，让键盘焦点回到游戏并开启声音。默认用 `W A S D` 移动，`J` 攻击，`K` 跳跃，`L` 防御。
4. 在右侧 **招式表** 选择 **已选玩家**。按 `⌘ K`（Windows 和 Linux 用 `Ctrl K`）可直接搜索所有角色，按 `Esc` 返回画布。回到终端按 `Ctrl+C` 关闭服务。

窄屏时用顶部左右两个侧栏图标打开菜单和招式表。竖屏小窗口的快速开局入口在画布下方。点击右上角的全屏图标放大画面，用 `Esc` 或右上角关闭按钮退出。浏览器限制原生全屏时，游戏会铺满当前窗口。

### 好友联机

保留本地网页服务，另开终端在仓库根目录启动中继。

```bash
npm ci --prefix relay --ignore-scripts --no-audit --no-fund
npm start --prefix relay
```

在两个新标签页打开[游戏](http://127.0.0.1:18765/)。点顶部 **联机**，房主创建房间，队友输入六位房间号。双方选角并准备后，由房主开始游戏。每个人都使用自己页面的 1P 键位。点房间号可回到面板。

默认中继只对本机开放。跨设备连接、HTTP、WebSocket、TCP、UDP、Docker 部署及重连规则见[联机指南](docs/online.md)。

### 游戏功能键

点击游戏画面右上方的 **功能键**，在全屏时也能打开。窄屏下入口可能只显示键盘图标。点击画布后可以直接按 F 键。如果浏览器或系统占用了按键，按住 `Option`（Mac）或 `Alt`（Windows 和 Linux），再按键盘顶部数字行对应的键。

| 功能键 | 配合 Option / Alt | 游戏内效果 |
| --- | --- | --- |
| F1 | `1` | 暂停或继续，配乐同步暂停 |
| F2 | `2` | 按引擎的输入步长推进一次，然后保持暂停 |
| F3 | `3` | 本局锁定 F6–F9，已经开启的无限魔力会保持开启 |
| F4 | `4` | 结束本局或退出回放 |
| F5 | `5` | 切换加速与常速，暂停时恢复常速 |
| F6 | `6` | 切换无限魔力，回放时改为切换信息显示 |
| F7 | `7` | 局中恢复血蓝（对战全员、闯关我方），结算后以原阵容再战 |
| F8 | `8` | 空投武器 |
| F9 | `9` | 清除武器和道具，闯关时还会清除场上敌人，保留囚犯 |
| F10 | `0` | 切换碰撞框与帧号，和左侧练习工具同步 |
| F11 / F12 | `-` / `=` | 主音量降低或提高 5 个百分点 |

**F6–F9 怎么解锁？** 普通对战默认可用，快速开始会自动解锁。从游戏菜单进入闯关时，打开功能键面板，点击 **解锁 F6–F9 和隐藏角色**。F3 造成的本局锁定只能通过开始新一局解除。

**怎样选队伍、给电脑选人？** 选人时按攻击键确认人物，再用左右键选队伍，跳跃键退回上一步。选 `Independent` 就与所有人为敌。所有人确认后有 5 秒等待其他玩家加入，按跳跃键可以缩短。接着选电脑人数，并逐个替电脑选人物和队伍。对战至少要有两方，所以最后一名电脑不能加入其余所有人共同的那一队。对战和闯关打完后回到对局选项，人物保留，闯关停在打到的那一关。通关的谢幕看完后回到模式选择。

**怎样换场地、难度和背景音乐？** 在对局选项里用上下键选中场地或难度，按攻击键换下一个。左右键随时换背景音乐，右上角显示曲名，开战时开始播放。闯关的音乐由关卡决定，左右键只管开和关。

**怎样直接再来一局？** 本地对战或闯关出现结算时，在返回选人前按 `F7`、`Option / Alt + 7`，或在功能键面板点 **回满血蓝再战**。对战保留本局抽到的角色和地图，闯关从最初所选关卡的开头重新挑战。联机、回放、锦标赛和本局已锁定的 F7 不支持此操作。

F3、F4 和闯关中的 F9 需要在 4 秒内再按一次确认。按 `Esc` 或点击面板外可取消。局中暂停时，回血、空投和清除操作要等到单步推进或继续游戏才生效。

联机时只有 F10、F11 和 F12 可用。它们只改变自己这一端的画面和音量，不影响队友和战局。

更新引擎后，请重新运行 `python tools/build_engine.py --release`，确保 `index.html`、`online.js`、`lf2_kate.js` 和 `lf2_kate.wasm` 版本一致。

### 直接进入某个版本

| 版本 | 本地入口 | 适合从哪里开始 |
| --- | --- | --- |
| LF2 v2.0a | [`?ed=vanilla`](http://127.0.0.1:18765/?ed=vanilla) | 狮子山森林第一关 |
| 凯特原版模式 | [`?ed=ver1`](http://127.0.0.1:18765/?ed=ver1) | 默认入口，查看凯特的招式 |
| 凯特隐藏模式 I | [`?ed=ver2`](http://127.0.0.1:18765/?ed=ver2) | 闯关 Plus 与隐藏关 5-7 |
| 凯特隐藏模式 II | [`?ed=ver3`](http://127.0.0.1:18765/?ed=ver3) | 2xPlus 小游戏和音乐盒 |
| NTSD 2.4 | [`?ed=ntsd`](http://127.0.0.1:18765/?ed=ntsd) | 终结之谷预设对战 |

端口被占用时，可用 `python tools/server.py 8080` 启动，随后把链接里的 `18765` 换成 `8080`。服务器仅监听本机回环地址。

### 切换 P1 键位

点击画布旁的 **P1 键位** 切换预设。页面上的键位说明和招式表里的按键取自引擎当前生效的设置，会随预设、版本和游戏内改键同步更新。方向按角色面向右侧演示，朝左时把向前的按键换成反方向。

| 预设 | 移动 | 攻击 | 跳跃 | 防御 |
| --- | --- | --- | --- | --- |
| 笔记本（默认） | W / A / S / D | J | K | L |
| 方向键 | ↑ / ↓ / ← / → | Z | X | C |
| 游戏内的控制设置 | 各版本自带，或在游戏内保存过的按键 | 同左 | 同左 | 同左 |

在游戏主菜单的 **Control Settings** 里可以逐个改键和改名，点 **SAVE** 后立即生效，下次打开仍然有效。每个版本各存一份，互不影响。网页存在浏览器的本地存储里，前两套预设的选择也会记住。桌面端存成文本文件 `controls-<版本>.txt`，删掉它就恢复默认：

| 系统 | 桌面端存放位置 |
| --- | --- |
| Windows | `%APPDATA%\lf2-desktop\` |
| macOS | `~/Library/Application Support/lf2-desktop/` |
| Linux | `$XDG_CONFIG_HOME/lf2-desktop/`，没有设置该变量时是 `~/.config/lf2-desktop/` |

存下的内容读不出来时改用默认键位，存不下来时只在这次运行内有效，两种情况主菜单底部都会说明。目前只支持键盘，没有手柄输入，也不能录制对局。

### 查找连招

以凯特版为例，在招式表搜索「急冻鸟」，找到巫师的「召唤急冻鸟」。先用 **防 + 前 + 跳** 放出冰球，接着按 **防** 变成追踪冰凌球，再按 **跳** 召唤。角色朝右、使用默认键位时，对应 `L + D + K → L → K`。

箭头表示接下一段，斜线表示任选一个键。特定状态的招式需要先满足标出的条件，例如在空中、翻滚中或抓住对手时。消耗只计当前一段。部分名称根据动作意译，列表包含同一招的不同出招路径，条目数不等于独立技能数。验证招式和闯关行为的步骤见[本地实测](docs/gameplay-tests.md)。已有本地构建可以[单独刷新招式和配乐信息](docs/resources.md#刷新招式和配乐信息)。

## 开发与排查

| 遇到的情况 | 可以先检查 |
| --- | --- |
| 找不到 `cargo` 或缺少 Wasm 目标 | 安装 Rust 后运行 `rustup target add wasm32-unknown-unknown`。 |
| 页面报清单或资源 404 | 核对 `dist/manifests/` 和 `dist/cas/` 是否出自同一次完整打包，详见[资源排查](docs/resources.md#排查)。 |
| 花屏、缺图或画面发糊 | 关掉左侧练习工具的 **GPU 渲染**，或在地址后加 `?render=cpu`，看是否恢复。确认当前路径与反馈问题的步骤见[画面异常时怎么办](docs/rendering.md#画面异常时怎么办)。 |
| 只有画面没有声音 | 单击画布，检查主音量，在 **音频设置** 中点击 **试音**。如果电平有变化但听不到，检查标签页静音和输出设备，或在普通浏览器窗口打开同一本地地址。 |
| 音效断续或有爆音 | 在控制台查看 `[LF2 audio]` 一行，正常应为 `worklet-wasm`。退回到其他路径时，括号内是原因。可在地址后加 `?audio=ring` 或 `?audio=script` 指定退路做对比。 |
| 凯特版只有音效 | 查看 **音频设置** 的背景音乐状态。若检测到静音曲目且有可用的同名原版音乐，可打开 **静音曲目使用原版配乐**。 |
| 修改页面或加载器后没有变化 | 编辑 [web/index.html](web/index.html) 或 [web/lf2_loader.js](web/lf2_loader.js)，重新运行 `python tools/build_engine.py --release` 同步到 `dist/` 后刷新。 |

引擎编排构建和资产打包分别由 [build_engine.py](tools/build_engine.py) 与 [build_assets.py](tools/build_assets.py) 负责。请保留源码中的修改，`dist/` 的内容会在下次构建时更新。

## 检查改动

```bash
python -m pip install -r requirements.txt
python tools/full_check.py
```

脚本依次检查忽略规则、Python 与 Node 脚本、联机中继、Rust 排版与 clippy，运行包括桌面端在内的全部 Rust 测试，再构建生产与 QA 两版 Wasm，核对原生与 Wasm 的模拟和画面是否一致。这些检查不需要游戏资源。加上作业名或步骤名可以只跑一部分，见[全量检查](docs/testing.md#全量检查)。

仓库所有者可在 [GitHub Actions](https://github.com/occcat/lf2-web/actions/workflows/ci.yml) 选择 **Run workflow**，在 Linux 上运行同一套步骤，勾选 `os_matrix` 会加上 macOS 与 Windows。各输入项见[手动 CI](docs/testing.md#手动-ci)。推送、PR 和定时任务都不会触发 CI。

详见[分级测试计划](docs/testing.md)与[贡献流程](docs/workflow.md)。[反馈问题](https://github.com/occcat/lf2-web/issues/new)时请附版本参数、浏览器、复现步骤和错误信息，隐去本机路径，不要上传游戏文件。

## 来源与使用范围

本项目是社区重制与跨端适配工具。致谢 [LF2-decomp](https://github.com/0xd34db8/LF2-decomp) 提供的逆向行为对照研究以及 Rust / WebAssembly 生态。Little Fighter 2 及各改版的名称、美术、音乐和数据归各自权利人所有。请自行准备有权使用的资源，并遵守各项目的使用和分发条件。
