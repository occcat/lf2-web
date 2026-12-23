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

凯特三个模式共用 Ver3 的音乐。各自的位图目录中请直接放置 `.bmp` 文件，保留原始文件名。打包时会自动跳过 `.db`（含 `Thumbs.db`）、`desktop.ini`、`.DS_Store` 和冗余 `*_mirror.bmp`，同时完整保留被 `.dat` 引用的精灵贴图（如 `jack_b.bmp`、`sharingan*_b.bmp`）。

如果资源已有独立存放位置，指向包含 `vanilla/`、`ntsd/`、`kate/` 等目录的共同父目录即可。以下示例适用于 macOS 和 Linux。

```bash
export LF2_RESOURCES="$HOME/Games/lf2-resources"
python tools/build_assets.py
```

如需生成无损压缩 CAS（Zstd-19 贴图/去密数据 + 一阶差分 Delta-PCM 音频），可传入 `--compress zstd` 或设置 `LF2_ASSET_COMPRESS=zstd`（若环境未安装 `zstandard` 会自动给出警告并回退至未压缩模式）：

```bash
python tools/build_assets.py --compress zstd
```

Windows 命令提示符中用 `set "LF2_RESOURCES=D:\Games\lf2-resources"` 设置路径。仅在专用目录中放置游戏文件，脚本会递归扫描并打包其中的多种文件。

## 输出与更新

| 输出 | 用途 |
| --- | --- |
| `dist/manifests/*.json` | 每个版本一份清单，记录逻辑路径、资源地址、角色招式和音乐映射。 |
| `dist/cas/` | 按内容摘要命名的共享文件。不同版本能引用同一份文件。 |
| `dist/bgm/` | 按系列划分的 MP3。音频转换依赖 `imageio-ffmpeg`。 |
| `dist/asset_report.json` | 汇总原版 UI 来源、压缩模式、转换类型、去重数量、音乐数量、垃圾清理、隔离项和各版容量。 |

打包前会检查五份 `data/data.txt` 和各组界面位图（原版 UI 允许通过 `vanilla-ui/` 或 `vanilla/lf2.exe` 任一路径满足）。检查通过仅说明输入路径存在。保留原始资源，避免手动修改 `cas/` 下的内容。重新打包会移除不再引用的缓存。打包时会重新转换修改时间晚于已有 MP3 的 WMA。如果替换同名文件时保留了旧时间戳，先移出对应的旧 MP3 再打包。

## 刷新招式和配乐信息

如果本地已有完整的 `dist/` 且只更新了招式表或音频界面，可以在项目根目录运行以下命令，无需重新编译引擎。首次使用仍需完成完整打包。

```bash
python tools/refresh_guides.py
cp web/index.html dist/index.html
```

刷新从 `dist/cas/` 读取清单引用的角色数据，并检查本地音乐。脚本先检查各版角色列表，再更新 `dist/manifests/`，保留其他资源映射。修改原始游戏资源后请重新运行 `python tools/build_assets.py`。

- **招式**按版本读取各角色的组合键、单键接招和自动跳转。分支汇合后按一条代表性路径继续展开，循环不会无限重复。缺少目标帧的指令不显示。合体与爆甲条件根据引擎规则另行补充。具体时机、距离和命中要求需要在实战中确认。
- **中文名**由 [move_names.py](../tools/move_names.py) 维护，适配当前五个版本。自定义改版复用同一角色编号或动作帧时，需核对名称和实际效果。
- **配乐**检查凯特版 MP3 的解码采样。全程静音的曲目记录在 `silentBgm` 中。有同名且检测到信号的原版曲目时，网页默认借用它，开关在 **音频设置** 中。保留原曲和关卡专用音轨，不下载任何音乐。网页电平反映音效通道的信号，无法确认系统扬声器实际发声。

## 排查

- **提示缺少输入**。对照终端列出的路径，检查是否多套了一层解压目录、`LF2_RESOURCES` 是否指向正确位置，以及 `vanilla-ui/` 或 `vanilla/lf2.exe` 是否就绪。
- **角色或地图不全**。核对版本和文件名大小写，再看报告中对应版本的 `characterCount`、`fileCount` 和 `quarantinedCount`。清单中的角色条目数和引擎实际可选人数可能不同。
- **加载中途报 404**。用报错的版本键找到对应 JSON，按其中的 `url` 检查资源是否存在。不要把另一批次的清单单独复制进来。
- **招式表图片缺失**。核对可选图片的繁体文件名。文本招式查询使用清单里的角色数据。

生成目录和自备资源均留在本机。仓库工作流只使用测试临时生成的微型数据，不会打包或发布本地合集。
