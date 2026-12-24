# lf2-bench

引擎热点路径的基准，不依赖第三方框架。原生程序与 Node 里的 Wasm 运行同一批用例，区别只在计时的一方。

```bash
# 原生。末尾可加一个名称片段只跑匹配的用例，--edition 换用其他版本的真实画面。
cargo run --release -p lf2-bench
cargo run --release -p lf2-bench -- --edition ntsd raster

# Wasm
cargo build --release -p lf2-bench --target wasm32-unknown-unknown
node crates/lf2-bench/wasm.cjs target/wasm32-unknown-unknown/release/lf2-bench.wasm
```

`--release` 与生产版 Wasm 的编译配置相同。衡量桌面端时改用 `--profile desktop`。

## 用例

| 前缀 | 内容 | 是否需要本地资源 |
| --- | --- | --- |
| `raster/` | 清屏、背景铺满、多精灵 | 否 |
| `raster/<版本>/` | 真实的标题、选人和八人对战画面，重放录下的绘制命令 | 是 |
| `assets/` | 位图解码、边缘平滑、行程编译、解压、校验、音效解码 | 否 |
| `audio/`、`lua/`、`net/` | 混音、脚本执行、联机数据包 | 否 |
| `sim/<版本>/` | 八人对战的单帧模拟 | 是 |

真实资源从最近一层祖先目录的 `dist/` 读取，也可用 `LF2_DIST_DIR` 指定。找不到时跳过相关用例。

输出是单次执行的微秒数。每个样本约半毫秒，短于系统的调度时间片，所以机器繁忙时中位数仍然可用。
比较两个构建时交替运行各几轮，取各自最低的中位数。

## 逐帧对照

`--trace` 固定输入跑完三个菜单、四张地图的八人对战和第一关，每帧输出一行模拟状态哈希与帧缓冲哈希。
只提速的改动不应改变任何一行，原生与 Wasm 的输出也应相同。

```bash
cargo run --release -p lf2-bench -- --trace > native.txt
node crates/lf2-bench/wasm.cjs target/wasm32-unknown-unknown/release/lf2-bench.wasm --trace > wasm.txt
cmp native.txt wasm.txt
```
