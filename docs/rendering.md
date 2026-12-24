# 渲染路径

每一帧先由 `Lf2Renderer` 记录成一串绘制命令，再选一条路径变成屏幕上的画面。三条路径显示的 `794×550` 个游戏像素完全相同，区别在于由谁绘制、由谁放大。

| 路径 | 谁绘制 | 谁放大 |
| --- | --- | --- |
| `gpu-compose` | GPU 着色器 | 同一块 GPU，像素边缘清晰 |
| `gpu-scale` | CPU 软件光栅 | GPU，像素边缘清晰 |
| `canvas2d` | CPU 软件光栅 | 浏览器，非整数倍时发糊 |

桌面端始终用 GPU 放大，只有前两条。没有可用显卡时改用系统的软件实现，由 CPU 绘制。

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

- 网页左侧练习工具的“GPU 渲染”，选择会记住。悬停可看到当前路径和降级原因。
- 地址参数 `?render=auto`、`?render=scale`、`?render=cpu`，依次表示自动、跳过 GPU 绘制、完全不用 GPU。优先于记住的选择。
- 桌面端 `--render auto` 或 `--render cpu`。启动日志的 `drawing=` 一项说明由谁绘制。

## 诊断

网页控制台以 `[LF2 render]` 开头的日志记录每次切换。另有：

- `__lf2KateWeb.getState()` 的 `renderPath` 与 `renderReason`。
- `__lf2KateWeb.getRenderDiagnostics()`，还包括显卡名称、输出分辨率和图集用量。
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
