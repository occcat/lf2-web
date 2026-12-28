# 本地资源准备

[返回安装步骤](../README.md#安装) · [查看打包脚本](../tools/build_assets.py)

当前脚本会一次生成五份清单。只有一套游戏数据时，仍可编译引擎或运行快速检查，无法用这条打包命令生成完整合集。原版 64 张 UI 位图既可直接放在 `resources/vanilla-ui/`，也可在目录为空时由打包脚本自动从 `resources/vanilla/lf2.exe` 内存提取，无需任何外部上游仓库或拆包工具。

## 输入目录

下面列出脚本识别的目录名。每个游戏目录需保留完整原始结构，包括 `data/`、角色、背景、音效等。只放一个 `data.txt` 无法进入游戏。在区分大小写的文件系统上，请保持示例中的拼写。

```text
resources/
├── vanilla/                    LF2 v2.0a（含 lf2.exe 时可自动提取原版 UI 位图）
│   ├── lf2.exe                 可选：vanilla-ui/ 不存在时作为 PE RT_BITMAP 回退来源
│   ├── data/data.txt
│   └── bgm/
├── vanilla-ui/                 可选：原版 LF2 v2.0a 的 64 张 .bmp 界面位图
├── ntsd/                       NTSD 2.4
│   ├── data/data.txt
│   └── bgm/
├── ntsd-ui/                    NTSD 的 .bmp 界面位图
├── kate/                       凯特 V1.00
│   ├── LF2_Kate_Ver1/data/data.txt
│   ├── LF2_Kate_Ver2/data/data.txt
│   ├── LF2_Kate_Ver3/
│   │   ├── data/data.txt
│   │   └── bgm/
│   └── 凱特大改版招式表.png      可选的图鉴页
└── kate-ui/                    凯特 V0.91 的 .bmp 界面位图
    ├── rsrc_ver1/
    ├── rsrc_ver2/
    └── rsrc_ver3/
```

凯特三个模式共用 Ver3 的音乐。各自的位图目录中请直接放置 `.bmp` 文件，保留原始文件名。打包时会自动跳过 `.db`（含 `Thumbs.db`）、`desktop.ini`、`.DS_Store`、引擎不会播放的 `.mid` 和冗余 `*_mirror.bmp`，不分大小写，同时完整保留被 `.dat` 引用的精灵贴图（如 `jack_b.bmp`、`sharingan*_b.bmp`）。

如果资源已有独立存放位置，指向包含 `vanilla/`、`ntsd/`、`kate/` 等目录的共同父目录即可。以下示例适用于 macOS 和 Linux。

```bash
export LF2_RESOURCES="$HOME/Games/lf2-resources"
python tools/build_assets.py
```

Windows 命令提示符中用 `set "LF2_RESOURCES=D:\Games\lf2-resources"` 设置路径。仅在专用目录中放置游戏文件，脚本会递归扫描并打包其中的多种文件。

## 输出与更新

| 输出 | 用途 |
| --- | --- |
| `dist/manifests/*.json` | 每个版本一份清单，记录逻辑路径、资源地址、角色招式和音乐映射。 |
| `dist/cas/` | 按内容摘要命名的共享文件，[大多已压缩](#压缩)。不同版本能引用同一份文件。 |
| `dist/bgm/` | 按系列划分的 MP3。音频转换依赖 `imageio-ffmpeg`。 |
| `dist/asset_report.json` | 汇总原版 UI 来源、压缩模式、转换类型、去重数量、音乐数量、垃圾清理、隔离项和各版压缩前后的容量。 |

打包前会检查五份 `data/data.txt` 和各组界面位图（原版 UI 允许通过 `vanilla-ui/` 或 `vanilla/lf2.exe` 任一路径满足）。检查通过仅说明输入路径存在。保留原始资源，避免手动修改 `cas/` 下的内容。重新打包会移除不再引用的缓存。打包时会重新转换修改时间晚于已有 MP3 的 WMA。如果替换同名文件时保留了旧时间戳，先移出对应的旧 MP3 再打包。

### 只剩打包好的 dist/ 时

原始资源不在手边、只有一份**未压缩**的 `dist/` 时，可以从它重新打包。先把它移到别处，脚本只读取它，结果写入新的 `dist/`：

```bash
mv dist dist-old
python tools/build_assets.py --from-dist dist-old
python tools/build_engine.py --release
```

两条路径共用写 `cas/` 和清单的代码，同一份资源得到的 `cas/`、`manifests/` 和 `bgm/` 逐字节相同，[test_web.py](../tests/test_web.py) 用合成资源核对这一点。未压缩的 `cas/` 正是压缩前的那份内容，垃圾文件会按现在的规则去掉。脚本先核对每个文件与文件名里的摘要，缺失或损坏时什么都不写。

有两点限制。旧脚本打包时漏掉的文件无法补回，例如 2026 年 12 月 25 日之前打的包缺忍者版的 `mirror.bmp` 与 `mirror2.bmp`，要用原始资源重打才有。压缩过的 `dist/` 不能当来源，其中的 `.dat` 已经不是原来的密文，所以旧的 `dist-old` 确认不再需要后才删。

## 压缩

打包默认用 Zstandard 压缩，内容没有损失，五个版本合计从约 690 MB 减到约 60 MB。需要先安装 `requirements.txt` 里的 `zstandard`，没有它时脚本报错退出，不会悄悄改成不压缩。确实需要未压缩的文件时，运行 `python tools/build_assets.py --compress none`，或设置 `LF2_ASSET_COMPRESS=none`。

| 文件 | 怎样存放 | 清单里的 `codec` |
| --- | --- | --- |
| 贴图 `.bmp` | 直接压缩 | `zstd-bmp` |
| 音效 `.wav` | 采样换成与前一个的差值，开头加上 `DP1\0` 标记，再压缩。没有这个标记，引擎会把差值当成声音播放 | `dpcm-zstd-wav` |
| 数据 `.dat` | 先解密成文本再压缩，密文几乎压不动 | `plain-zstd-dat` |
| 角色头像 `sprite/kate/*_f.bmp`、`sprite/sys/*_f.bmp` | 不压缩，网页用 `<img>` 直接显示 | `raw` |
| 文本 `.txt` | 不压缩，引擎直接读取 `control.txt` 的原始字节 | `raw` |
| 录像 `.lfr` | 不压缩，本身已经压缩过 | `raw` |

压缩过的文件由引擎读取时解压，网页和服务器原样传送，不要加 `Content-Encoding`。给引擎增加新的读取途径时，先确认它会解压，再在打包脚本里压缩对应的类型。

### 清单里的文件

`files` 以游戏内路径为键，每一项的字段固定，不压缩时也都有：

| 字段 | 含义 |
| --- | --- |
| `url` | 相对 `dist/` 的地址，不含主机名。未压缩的是 `cas/<原内容>.<扩展名>`，压缩过的是 `cas/<原内容>-<线上字节>.<扩展名>.zst` |
| `compressedSize` | **线上字节数**，也就是下载的文件大小。没有压缩时与 `size` 相同，显示下载进度时用它 |
| `size` | **解压后的字节数**，也就是对下载内容做一次 Zstandard 解压得到的长度，估算内存时用它。`.dat` 比加密的原始文件少 123 字节，`.wav` 多 4 字节的标记 |
| `codec` | 编码方式，见上表 |
| `sha256` | **线上字节**的完整 SHA-256，压缩和不压缩的文件都有。核对下载内容用它，不用先解压 |

- 地址里的“原内容”是打包前内容的 SHA-256 前 20 位，在压缩和不压缩的构建里都一样，测试靠它认出同一份文件。“线上字节”是压缩结果的 SHA-256 前 8 位，换了压缩器版本，地址也跟着变，浏览器不会沿用旧缓存。文件名里的两段都是截短的，只用来认文件，核对内容以 `sha256` 字段为准。
- 同一个文件名的内容永远不变，可以长期缓存。清单和 `bgm/` 里的音乐不是这样：音乐按曲名存放，清单只记录地址，没有大小和摘要。
- 联机时双方要有相同的数据文件，网页用清单里 `.dat` 与 `.txt` 的地址和大小算出兼容摘要。重新打包成压缩版后这些字段会变，**资源压缩与未压缩的两方不能一起联机**，双方都要换成同一种。
- 清单顶层的 `compression` 是 `zstd` 或 `none`，`compressedBytes` 和 `totalBytes` 是全部条目的 `compressedSize` 与 `size` 之和。多个路径可以指向同一个地址，这两个数按路径重复计算，按字节显示进度时要先按 `url` 去重。

### 整个目录上传

`dist/` 可以原样上传到任何静态文件服务。清单里全是相对地址，不依赖服务器改写路径或目录索引，类型由后缀决定：`.zst` 是 `application/zstd`，`.bmp`、`.mp3`、`.json`、`.png` 用各自的常见类型，`.txt` 按纯文本，其余按 `application/octet-stream`。`.zst` 文件要当作普通内容传送，服务器加上 `Content-Encoding: zstd` 会让浏览器提前解压，`sha256` 就对不上了。

## 刷新招式和配乐信息

如果本地已有完整的 `dist/` 且只更新了招式表或音频界面，可以在项目根目录运行以下命令，无需重新编译引擎。首次使用仍需完成完整打包。

```bash
python tools/refresh_guides.py
cp web/index.html dist/index.html
```

刷新从 `dist/cas/` 读取清单引用的角色数据，并检查本地音乐。资源压缩过时需要安装 `zstandard`。脚本先检查各版角色列表，再更新 `dist/manifests/`，保留其他资源映射。修改原始游戏资源后请重新运行 `python tools/build_assets.py`。

- **招式**按版本读取各角色的组合键、单键接招和自动跳转。分支汇合后按一条代表性路径继续展开，循环不会无限重复。缺少目标帧的指令不显示。合体与爆甲条件根据引擎规则另行补充。具体时机、距离和命中要求需要在实战中确认。
- **中文名**由 [move_names.py](../tools/move_names.py) 维护，适配当前五个版本。自定义改版复用同一角色编号或动作帧时，需核对名称和实际效果。
- **配乐**检查凯特版 MP3 的解码采样。全程静音的曲目记录在 `silentBgm` 中。有同名且检测到信号的原版曲目时，网页默认借用它，开关在 **音频设置** 中。保留原曲和关卡专用音轨，不下载任何音乐。网页电平反映音效通道的信号，无法确认系统扬声器实际发声。

## 排查

- **提示缺少输入**。对照终端列出的路径，检查是否多套了一层解压目录、`LF2_RESOURCES` 是否指向正确位置，以及 `vanilla-ui/` 或 `vanilla/lf2.exe` 是否就绪。
- **角色或地图不全**。核对版本和文件名大小写，再看报告中对应版本的 `characterCount`、`fileCount` 和 `quarantinedCount`。清单中的角色条目数和引擎实际可选人数可能不同。
- **加载中途报 404**。用报错的版本键找到对应 JSON，按其中的 `url` 检查资源是否存在。不要把另一批次的清单单独复制进来。
- **招式表图片缺失**。核对可选图片的繁体文件名。文本招式查询使用清单里的角色数据。

生成目录和自备资源均留在本机。仓库工作流只使用测试临时生成的微型数据，不会打包或发布本地合集。
