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

压缩过的文件由引擎读取时解压，网页和服务器原样传送，不要加 `Content-Encoding`。给引擎增加新的读取途径时，先确认它会解压，再在打包脚本里压缩对应的类型。只要文件头的地方也一样：开局前按贴图尺寸估算加载工作量，读的是解出来的第一个数据块。直接看压缩后的字节会得到 0，加载画面被跳过，贴图留到战斗中才解码。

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

`dist/` 可以原样上传到任何静态文件服务。清单里全是相对地址，不依赖服务器改写路径或目录索引。想把一部分文件放到别处，见[发布到对象存储](#发布到对象存储)。文件类型由后缀决定：`.zst` 是 `application/zstd`，`.bmp`、`.mp3`、`.json`、`.png` 用各自的常见类型，`.txt` 按纯文本，其余按 `application/octet-stream`。`.zst` 文件要当作普通内容传送，服务器加上 `Content-Encoding: zstd` 会让浏览器提前解压，`sha256` 就对不上了。

## 发布到对象存储

大文件放到 S3 兼容的对象存储上，网站自己只提供页面、清单和小文件。页面那一侧的约定见[资源放在对象存储上](loading.md#资源放在对象存储上)，这一节是怎样上传。

### 准备

```bash
python -m pip install -r requirements-publish.txt
```

存储的位置用参数或环境变量给出，两者都有时以参数为准：

```bash
export LF2_S3_ENDPOINT=https://s3.example.com
export LF2_S3_REGION=auto
export LF2_S3_BUCKET=games
export LF2_S3_PREFIX=lf2
export LF2_ASSET_BASE_URL=https://files.example.com/lf2
export LF2_ASSET_MIN_SIZE=65536
```

| 环境变量 | 参数 | 含义 |
| --- | --- | --- |
| `LF2_S3_ENDPOINT` | `--endpoint` | 上传用的服务地址，不填是 AWS |
| `LF2_S3_REGION` | `--region` | 区域，按服务商的说明填写，不填时用 AWS 配置里的 |
| `LF2_S3_BUCKET` | `--bucket` | 存储桶。不填时所有文件都留在网站上 |
| `LF2_S3_PREFIX` | `--prefix` | 桶里的目录，不填是最上层 |
| `LF2_S3_ADDRESSING` | `--addressing` | 桶名写在路径里（`path`）还是域名里（`virtual`），默认 `auto`。连不上自建服务时试 `path` |
| `LF2_ASSET_BASE_URL` | `--base-url` | **浏览器读取用的地址**，与桶里的 `--prefix` 对应。常与上传地址不同，例如 CDN 的域名 |
| `LF2_ASSET_MIN_SIZE` | `--min-size` | 从多少字节起放到对象存储，默认 `0`，即全部 |

账号密钥没有对应的参数，只从 AWS 工具通用的位置读取：环境变量 `AWS_ACCESS_KEY_ID` 和 `AWS_SECRET_ACCESS_KEY`，或 `~/.aws/` 里的配置，用 `AWS_PROFILE` 选择。脚本不保存也不打印密钥。密钥要能列出、读取和写入这个桶，只有清理才需要删除权限。

桶还要允许公开读取 `--prefix` 下的文件，在服务商的控制台设置。这等于把这些游戏文件公开分发，请先确认有权这样做。跨源规则可以用脚本加上，原有的规则保留：

```bash
python tools/publish_assets.py cors --origin https://game.example.com
```

`--origin` 是网站的来源，只有协议、域名和端口，可以写多次。有的服务不支持这个接口，也要在控制台设置，允许这个来源的 `GET` 即可。

### 发布

1. 先看看会上传什么。这一步不连接对象存储。

   ```bash
   python tools/publish_assets.py publish --dry-run
   ```

2. 上传，并把改写过的清单写到另一个目录。每次用一个新目录，回滚时还要用。

   ```bash
   python tools/publish_assets.py publish --out ../lf2-release-1/manifests
   ```

3. 检查浏览器能不能读到。脚本以网站的来源读取一个文件，核对内容、跨源、编码和缓存。

   ```bash
   python tools/publish_assets.py check --origin https://game.example.com
   ```

4. 把 `dist/` 部署到网站，其中的 `manifests/` 换成第 2 步得到的那一份。达到阈值的文件可以不放。

脚本先核对清单引用的每个文件，缺失或损坏时什么都不上传。文件全部上传成功后才上传清单，最后写出 `--out`，中途失败时已经发布的版本不受影响，重新运行会接着传完。`cas/` 里已经有的文件不再上传；音乐的文件名不随内容变化，所以还要比较摘要，换过的会覆盖。`dist/` 始终不改，里面的清单一直是相对地址。

桶里也有一份清单，只供清理时查看哪些文件还在用。网站用的是 `--out` 里的那一份。

| 内容 | `Cache-Control` | 原因 |
| --- | --- | --- |
| `cas/` | `public, max-age=31536000, immutable` | 文件名对应的内容永远不变 |
| `bgm/`、`manifests/` | `no-cache` | 同名文件会更新，每次使用前向服务器确认，没有变化就不重新下载 |

### 改写链接，还是由网站转向

| | 改写清单里的链接 | 网站返回 302 |
| --- | --- | --- |
| 发布时 | 给出 `--base-url` | 用 `--redirect`，不给 `--base-url` |
| 清单 | 上传了的文件是完整地址，其余是相对地址 | 与 `dist/` 里的完全相同 |
| 网站要做的 | 提供静态文件 | 对自己没有的 `cas/` 和 `bgm/` 文件，返回 302，转到对象存储的地址加上原来的路径 |
| 代价 | 换域名要重新发布清单 | 每个大文件多一次到网站的往返 |

一般用第一种。需要按请求决定去处，或要给每个请求签名时用第二种。

### 阈值怎样选

每个文件都有一次往返的开销，小文件放在哪里传得都差不多，大文件才占带宽。五个版本合计：

| `--min-size` | 对象存储 | 网站 |
| --- | --- | --- |
| `0` | 2394 个，109.6 MB | 无 |
| `16384` | 883 个，101.8 MB | 1511 个，7.8 MB |
| `65536` | 245 个，79.9 MB | 2149 个，29.7 MB |
| `262144` | 56 个，62.0 MB | 2338 个，47.6 MB |

- 网站带宽小或按流量计费：选 `0` 或 `16384`。
- 对象存储按请求次数收费，或离玩家比网站远：选 `65536`。
- 音乐每首约 1–4 MB，在这几档里都会放到对象存储。

阈值只影响链接，随时可以改了重新发布，玩家已经下载过的文件不会重新下载。

### 回滚

把网站上的 `manifests/` 换回上一次 `--out` 的目录，引擎和网页也换回同一次的版本。旧文件还在桶里，不用重新上传。

有两种情况换不回来：音乐被同名的新文件覆盖过，或者旧文件已经清理掉。

### 清理旧文件

发布从不删除文件。不再需要的文件用单独的命令清理，默认只列出来：

```bash
python tools/publish_assets.py cleanup
```

它只看 `--prefix` 下的 `cas/` 和 `bgm/`，列出**没有被桶里任何一份清单引用**的文件，别的目录里的清单也算。最近一天上传的不列出，用 `--min-age-days` 调整。找不到清单，或有清单读不懂时，什么都不删。确认要永久删除时，重复一遍桶名：

```bash
python tools/publish_assets.py cleanup --confirm games
```

桶里的清单是最近一次发布的那一份，**所以先确认新清单已经部署到网站，再过几天才清理**。太早清理，还开着旧页面的玩家会读不到文件，也不能再回滚。不要和发布同时运行。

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
