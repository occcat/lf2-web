# 分级测试计划

先确认这次改动会影响什么，再选择能验证这些行为的最低级别。涉及多个层次时叠加执行。时间为排期参考，下载速度、工具链缓存和资源规模都会影响实际耗时。

| 级别 | 适用改动 | 验证内容 | 时间与成本 |
| --- | --- | --- | --- |
| L0 静态检查 | 文档、忽略规则、所有提交 | 暂存差异、相对链接、文件范围、语法 | 秒级，无额外下载 |
| L1 快速测试 | 脚本、网页、打包、服务器、CI | 内联脚本、合成输入、清单去重、缺失输入保护和 HTTP 响应 | 通常数秒，首次安装 Python 依赖需联网 |
| L2 完整编译 | 上游版本、补丁、导出接口、编译和链接参数 | 从干净上游应用补丁、编译、验证 JS 和 Wasm | 缓存命中时约几十秒，冷启动预留数分钟和数 GB 磁盘 |
| L3 本地联调 | 版本切换、实际资源、输入、音频、场景 | 用自备资源在浏览器运行受影响路径 | 预留 5–15 分钟，需要本地数据、内存和人工观察 |

## L0 与 L1

从仓库根目录运行。首次安装见 [README](../README.md#安装)。快速测试还需要 Node.js，CI 使用 24。测试用的 1 像素位图和数据索引在临时目录中生成，不读取本地游戏资源。

```bash
git diff --cached --check
git ls-files --cached --ignored --exclude-standard
git check-ignore .worktree/probe resources/ dist/ LF2-decomp/ emsdk/ .env
python -m compileall -q tools tests
python -m unittest discover -s tests -v
```

第二条命令应无输出，第三条应列出所有探测路径。修改工作流后用 `actionlint .github/workflows/ci.yml` 检查语法和表达式。修改文档后检查页内锚点、相对链接和示例命令。

## L2

使用独立 worktree 中的全新上游检出。加载 Emscripten 7.0.5 环境后执行以下命令。已有补丁的目录会被保护，勿清空别人的修改来重新跑测试。

```bash
python tools/apply_wasm_patches.py
python tools/build_wasm.py
cmp web/index.html dist/index.html
cmp web/online.js dist/online.js
node --check dist/lf2_kate.js
node -e 'new WebAssembly.Module(require("fs").readFileSync("dist/lf2_kate.wasm"))'
```

核对退出码、四个输出文件及导出接口与网页调用是否匹配。构建后复用两个目标文件，用 Node 运行 SDL 软件渲染测试。该步骤通常只额外耗时数秒，使用内存里的合成位图，无需下载游戏资源。

```bash
src=LF2-decomp/lifted/src
em++ -std=c++20 -O2 -UNDEBUG -sUSE_SDL=2 -sENVIRONMENT=node \
  -I"$src" -I"$src/core" tests/renderer.cpp \
  build_wasm_obj/src_graphics_{renderer,embedded_ui_web}.o -o build_wasm_obj/test_renderer.js
node build_wasm_obj/test_renderer.js
```

预期输出 `Renderer checks passed`。覆盖左右朝向、正常变身贴图、越界与缺图回退、隐藏帧和纹理缓存失效。

## L3

1. 按[资源说明](resources.md)准备本地数据。改动打包脚本时在独立输出目录验证重建，核对五份清单引用的文件大小、摘要和背景音乐路径。
2. 运行 `python tools/server.py`，用 `ego-browser` 打开 [本地首页](http://127.0.0.1:18765/)。记录浏览器、版本参数和初始状态。
3. 依次检查 `ver1`、`ver2`、`ver3`、`ntsd`、`vanilla`。每次等待状态栏切换至目标版本并显示角色和地图，检查页面是否停留在资源挂载错误。
4. 从原版进入第一关，确认状态栏显示战斗中和 `Lion Forest`。涉及输入或声音时另测键位、焦点、试音和切换后的背景音乐。未实测的路径要明确注明。
5. 涉及变身渲染时，分别直接选择觉醒凯特和从普通凯特变身，等出场闪烁结束后向左、向右各用一次防、前、攻。检查集气时角色、光圈和进度条，确认释放后仍可正常移动。
6. 涉及功能键时，按 [功能键表](../README.md#游戏功能键) 逐项对照按钮与组合键，确认 F1 暂停同步配乐，F2 推进后仍暂停，F7 恢复时配乐不断。先验证 F6–F9，再确认 F3 锁定和新一局重置。用全新页面从菜单进入普通闯关，检查解锁前后、清敌确认、搜索框焦点、全屏和窄屏布局。
7. 关闭测试页和服务，只在 PR 中记录必要的脱敏证据。

## 本地战斗回归

大批量改动判定、变身、招式表或闯关时，参考[战斗回归步骤](gameplay-tests.md)追加沙包与闯关验证。先按版本抽查，再并行跑完整矩阵，留出数分钟至数十分钟 CPU 时间。无头引擎不检查画面与声音，保留上面的浏览器检查。

## 联机回归

- L1 在根目录执行 `npm ci --prefix relay --ignore-scripts --no-fund --no-audit`、`npm test --prefix relay` 和 `node --check web/online.js`。单机临时端口的四协议同房、重连、超时、不同步、乱序和模拟延迟测试只用合成命令，无需游戏数据，安装后约一秒。
- L2 按前文完成构建并运行 `python tools/build_qa.py`。实际玩法验证需本地资源，留出几分钟 CPU 和四个独立 Wasm 实例的内存。
- L3 按[联机指南](online.md)用 Ego Lite 分别开 2–4 个页面。检查双方输入、敌我血条、选角、地图、电脑补位、闯关、波次、结算和再开。对局期间刷新一个页面，核对其余页面暂停、恢复后帧号继续以及原席位仍能移动。离开后检查 `/healthz`。跨设备与真实公网延迟另记。

```bash
for ed in vanilla ver1 ver2 ver3 ntsd; do
  node tests/qa_online.cjs "$ed" 10000 || break
done
node relay/qa-wasm.mjs
node relay/qa-wasm.mjs --long
```

第一项对每版四种配置逐帧比较两端。第二项让真实 HTTP、WS、TCP 和 UDP 连接加入同一个房间，中途换新实例重放。第三项加速中继时钟，覆盖跨包重放与持续轮询。这些测试不测图像、声音或真实网络手感。

## 手动 CI

[工作流](../.github/workflows/ci.yml)只有 `workflow_dispatch` 触发器。默认执行忽略规则检查与 L1，`build_wasm=true` 时在快速检查通过后执行 L2。L3 只在本机进行。

```bash
gh workflow run ci.yml --ref main
# 如需完整编译，改用这一条
gh workflow run ci.yml --ref main -f build_wasm=true
```

PR 或 MR 中按级别注明执行环境、步骤、实际结果、失败原因与修复后的复测情况。明确列出跳过的项目和原因，结论只覆盖已经验证的行为。
