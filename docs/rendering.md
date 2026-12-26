# 渲染路径

每一帧先由 `Lf2Renderer` 记录成一串绘制命令，再选一条路径变成屏幕上的画面。三条路径显示的 `794×550` 个游戏像素完全相同，区别在于由谁绘制、由谁放大。

| 路径 | 谁绘制 | 谁放大 |
| --- | --- | --- |
| `gpu-compose` | GPU 着色器 | 同一块 GPU，像素边缘清晰 |
| `gpu-scale` | CPU 软件光栅 | GPU，像素边缘清晰 |
| `canvas2d` | CPU 软件光栅 | 浏览器，非整数倍时发糊 |

桌面端始终用 GPU 放大，只有前两条。没有可用显卡时改用系统的软件实现，由 CPU 绘制。

## 画面异常时怎么办

花屏、缺图、颜色不对、画面发糊或停住时，按下面几步排查。模拟不受渲染方式影响，这些操作都不会中断对局。

1. **看当前走的是哪一级**。点侧栏左下角的小虫图标打开调试面板，“渲染”一行写着当前路径，退回过 CPU 时还会写明原因。
2. **改用 CPU**。在调试面板里点一下“GPU 渲染”关掉它，立即生效，选择会记住。页面已经看不清时，在地址后面加 `?render=cpu` 重新打开，已有其他参数时加 `&render=cpu`。桌面端用 `--render cpu` 启动。
3. **对比结果**。改用 CPU 后恢复正常，说明问题出在显卡绘制或放大。仍然异常，说明与显卡无关，多半是资源或游戏逻辑的问题。
4. **把信息发回来**。先切回出问题的渲染方式，让异常画面留在屏幕上，按 F12 打开控制台（Safari 需先在设置中启用开发者功能），执行下面这行，内容会复制到剪贴板。连同截图、所用版本和当时的招式一起发到[反馈页面](https://github.com/occcat/lf2-web/issues)。

```js
copy(JSON.stringify(__lf2KateWeb.getRenderDiagnostics(), null, 2))
```

| 字段 | 含义 |
| --- | --- |
| `path`、`reason` | 当前路径与降级原因 |
| `wrongPixels` | GPU 比软件光栅画错了多少像素。0 表示画面内容正确，问题在放大或显示环节。`null` 表示当前画面不是 GPU 画的 |
| `history` | 打开页面以来最近 20 次切换的时间、路径和原因 |
| `gpu`、`browser`、`size`、`pixelRatio` | 显卡、浏览器、输出分辨率和系统缩放 |
| `drawing` | 图集用量，以及最近一帧没有交给 GPU 的原因 |

桌面端请附上终端里以 `[lf2-desktop]` 开头的日志。

常见的降级原因：

| `reason` | 说明 |
| --- | --- |
| `chosen by the player` | 开关已关闭，或地址里有 `render` 参数 |
| `WebGL2 unavailable` | 浏览器没有开启硬件加速，或显卡被浏览器列入黑名单 |
| `WebGL2 without a graphics card` | 浏览器用 CPU 模拟显卡，常见于虚拟机、远程桌面和缺少显卡驱动的系统。直接用 CPU 绘制更快 |
| `self-check` 开头 | 显卡画错了测试画面，或浏览器改动了读回的像素，例如 Firefox 开启 `privacy.resistFingerprinting` 时 |
| `GPU context lost` | 显卡驱动重置或系统收回了显存，通常会自动恢复。累计三次后需手动重新打开开关 |
| `engine and page are different versions` | 页面与引擎不是同一次构建，清除缓存后刷新 |

## 选择与降级

默认从上往下取第一条能用的路径。GPU 绘制启用前要先画一张测试画面并读回，一个像素都不能错。

| 情况 | 处理 |
| --- | --- |
| 着色器还在编译 | 先用 `gpu-scale`，编译完成后切换 |
| 着色器编译失败、自检不一致、绘制时报错、引擎与页面版本不配套 | 改用 `gpu-scale` |
| 没有 WebGL2、WebGL2 是软件模拟的、放大着色器不可用 | 改用 `canvas2d` |
| 网页的 GPU 上下文丢失 | 当场改用 `canvas2d`，恢复后升回。累计三次后不再自动尝试 |
| 桌面端的显卡报错或设备丢失 | 重建设备并继续，反复失败后换用软件实现 |
| 单帧画面超出图集或列表容量 | 只有这一帧由 CPU 绘制 |

切换不影响模拟，也不需要重画场景：绘制命令一直保留到下一帧，换路径时直接用它补画当前画面。

手动选择：

- 网页调试面板里的“GPU 渲染”，选择会记住。面板的“渲染”一行写着当前路径和降级原因。
- 地址参数 `?render=auto`、`?render=scale`、`?render=cpu`，依次表示自动、跳过 GPU 绘制、完全不用 GPU。优先于记住的选择。
- 桌面端 `--render auto` 或 `--render cpu`。启动日志的 `drawing=` 一项说明由谁绘制。

## 诊断

网页控制台以 `[LF2 render]` 开头的日志记录每次切换。另有：

- `__lf2KateWeb.getState()` 的 `renderPath` 与 `renderReason`。
- `__lf2KateWeb.getRenderDiagnostics()`，字段见[上文](#画面异常时怎么办)。
- `Module.countWrongPixels()`，用软件光栅重画当前画面，返回 GPU 画错的像素数，正常为 0。它会等待 GPU，只用于排查。

## GPU 如何做到逐像素一致

显卡自带的混合在不同型号上取整不同，多层半透明叠加后差异会累积。因此不逐个绘制四边形，而是用一次全屏绘制逐像素计算：

1. CPU 把命令裁剪成四边形，再把画面分成 `32×32` 的小块，记下每块按先后顺序覆盖了哪些四边形。整块被不透明内容盖住时，下面的记录直接丢弃。
2. 着色器对每个像素依次叠加所在小块的四边形，用与软件光栅相同的整数运算。

数据布局写在 [compose.rs](../crates/lf2-render/src/compose.rs) 开头。同一份算法有三个实现，改动时要一起改，并递增 `COMPOSE_ABI`：

| 文件 | 用途 |
| --- | --- |
| [compose.glsl](../crates/lf2-render/src/compose.glsl) | 网页，随 Wasm 一起分发 |
| [compose.wgsl](../crates/lf2-render/src/compose.wgsl) | 桌面端 |
| [reference_gpu.rs](../crates/lf2-render/src/reference_gpu.rs) | 测试用，没有显卡也能检查命令编码 |

## 贴图与显存

图集固定占 64 MiB，分成 1024 个 `128×128` 的页。贴图按页切开，某一页第一次被画到时才上传。放满后替换最久没有画到的页，正在显示的不会被替换。一局对战同屏通常用到几十到两百多页。

## 验证

| 检查 | 命令 |
| --- | --- |
| 命令编码与软件光栅对拍 | `cargo test -p lf2-render -p lf2-golden -p lf2-app` |
| 真实显卡画合成场景 | `cargo test -p lf2-desktop`，没有显卡的机器自动跳过 |
| 真实显卡画五版实战 | `cargo test -p lf2-desktop --release -- --ignored real_battles`，需要 `dist/` |
| 网页的路径选择与降级 | `node --test tests/lf2_render.test.cjs` |
| 网页实际画面 | 在浏览器中对战，反复调用 `Module.countWrongPixels()` |

已在下列环境确认默认使用 `gpu-compose`，并且与软件光栅逐像素相同：

| 系统与显卡 | 浏览器或后端 | 核对内容 |
| --- | --- | --- |
| Windows，RX 9070 XT | Chrome 159、Edge 159，另有 ANGLE 的 OpenGL 与 Vulkan 后端 | 真实对战 |
| Windows，RX 9070 XT 与 AMD 集成显卡 | 桌面端的 Vulkan 与 DX12 | 真实对战 |
| macOS，Apple M1 Pro | Chromium 160、Safari 27 | 真实对战 |
| macOS，Apple M1 | Firefox 162 | 测试画面 |

Firefox 在 Windows 上只用软件模拟的显卡核对过测试画面。手机浏览器和 Linux 的真实显卡尚未测过，遇到不兼容时由启动自检退回 CPU。
