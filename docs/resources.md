# 本地资源准备

[返回安装步骤](../README.md#安装) · [查看打包脚本](../tools/build_assets.py)

当前脚本会一次生成五份清单。只有一套游戏数据时，仍可编译 Wasm 或运行快速检查，无法用这条打包命令生成完整合集。界面位图需要事先准备好，脚本不会从可执行文件中提取它们。

## 输入目录

下面列出脚本识别的目录名。每个游戏目录需保留完整原始结构，包括 `data/`、角色、背景、音效等。只放一个 `data.txt` 无法进入游戏。在区分大小写的文件系统上，请保持示例中的拼写。

```text
resources/
├── vanilla/                    LF2 v2.0a
│   ├── data/data.txt
│   └── bgm/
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

原版界面来自上游检出的 `LF2-decomp/lifted/data/ui/`。先运行一次 `python tools/apply_wasm_patches.py` 准备这个目录。凯特三个模式共用 Ver3 的音乐。各自的位图目录中请直接放置 `.bmp` 文件，保留原始文件名。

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
| `dist/cas/` | 按内容摘要命名的共享文件。不同版本能引用同一份文件。 |
| `dist/bgm/` | 按系列划分的 MP3。音频转换依赖 `imageio-ffmpeg`。 |
| `dist/asset_report.json` | 汇总转换类型、去重数量、音乐数量、隔离项和各版容量。 |

打包前会检查五份 `data/data.txt` 和各组界面位图。检查通过仅说明输入路径存在。保留原始资源，避免手动修改 `cas/` 下的内容。重新打包会移除不再引用的缓存。替换同名 WMA 后，先将对应旧 MP3 移出输出目录再运行打包，否则脚本会复用旧文件。

## 排查

- **提示缺少输入**。对照终端列出的路径，检查是否多套了一层解压目录，以及 `LF2_RESOURCES` 是否指向正确位置。
- **角色或地图不全**。核对版本和文件名大小写，再看报告中对应版本的 `characterCount`、`fileCount` 和 `quarantinedCount`。清单中的角色条目数和引擎实际可选人数可能不同。
- **加载中途报 404**。用报错的版本键找到对应 JSON，按其中的 `url` 检查资源是否存在。不要把另一批次的清单单独复制进来。
- **招式表图片缺失**。核对可选图片的繁体文件名。文本招式查询使用清单里的角色数据。

生成目录和自备资源均留在本机。仓库工作流只使用测试临时生成的微型数据，不会打包或发布本地合集。
