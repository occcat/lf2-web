# 从工作分支到合并

[返回协作约定](../AGENTS.md) · [选择测试级别](testing.md) · [PR 正文模板](../.github/pull_request_template.md)

每个方案使用自己的工作分支和 worktree。方案内每完成一个小里程碑就在该分支上独立提交。跨仓库任务对每个仓库分别完成以下步骤，并在各自的 PR 或 MR 中互相引用。

## 1. 同步主工作区并查重

在项目根目录执行。下面使用 Bash，后续命令沿用同一终端的变量。将 `asset-cache` 换成这次方案的简短英文名称。所有分支名使用英语，建议用小写单词和连字符。若 `$USER` 未设置或含非英文字符，先在当前终端设置英文用户名。

```bash
ROOT=$(git rev-parse --show-toplevel)
BRANCH="$USER/asset-cache"
TREE="$ROOT/.worktree/$BRANCH"
(
  set -eu
  cd "$ROOT"
  test -z "$(git status --porcelain)"
  git switch main
  git fetch --prune origin
  git merge --ff-only origin/main
  test "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)"
  git check-ignore -q .worktree/probe
  git check-ref-format --branch "$BRANCH"
  git worktree list
  test ! -e "$TREE"
  test -z "$(git branch --list "$BRANCH")"
  remote=$(git ls-remote --heads origin "refs/heads/$BRANCH")
  test -z "$remote"
  git worktree add -b "$BRANCH" "$TREE" main
)
```

仅在整段成功后进入 `cd "$TREE"`。任何重名都要另取英文名并重新检查。不要复用其他方案的目录或覆盖已有分支。若主工作区有未提交内容、本地领先远端或历史出现分叉，先核对并保留已有工作，避免强制重置。

## 2. 逐个里程碑提交

在 worktree 里只暂存本次改动，检查 `git diff --cached --stat`、`git diff --cached --check` 和实际差异。留意意外带入的资源、生成物和用户目录。不要使用 `git add -f` 绕过忽略规则。

按 [Conventional Commits](https://www.conventionalcommits.org/zh-hans/v1.0.0/) 写提交信息。标题为 `类型(可选范围): 中文摘要`，空一行再写中文正文。尽量写清修改了什么、为什么修改。标题与正文都必须填写，测试流水、任务状态、签名和无关说明留在提交信息之外。

```text
fix(assets): 在写入清单前检查全部版本目录

先检查各版本的数据索引和界面位图，再开始生成清单。
缺少任何一组输入时提前退出，避免覆盖上一次可用的资源映射。
```

纯格式化改动单独提交，并把完整哈希写入 [.git-blame-ignore-revs](../.git-blame-ignore-revs)。每个本地仓库执行一次 `git config blame.ignoreRevsFile .git-blame-ignore-revs`，`git blame` 就会跳过这些提交。该设置由所有 worktree 共用，检出没有这个文件的旧提交时 `git blame` 会报错，先合入最新 `main`，或执行 `git config --unset blame.ignoreRevsFile` 关闭。

## 3. 验证、推送与直接合并

1. 在 worktree 对照 `git diff origin/main...HEAD` 列出受影响路径，按[分级计划](testing.md)测试。记录环境、命令、实际输出、耗时和未覆盖项。修复失败后重测。全量验证用[检查脚本](testing.md#全量检查)在远程执行机或本机完成。改了玩法或游戏数据的，另外[跑原版对拍](testing.md#合并前跑原版对拍)，它不在全量检查里。CI 只由用户本人触发，见[谁来运行](testing.md#谁来运行)。
2. 确认工作区干净。执行 `git push -u origin "$BRANCH"`，记录 `TIP=$(git rev-parse HEAD)`。如果分支在测试期间被他人创建，停止并重新查重，不要强推。
3. 以 `main` 为目标，用中文填写[五段正文](../.github/pull_request_template.md)。GitHub 使用 `gh pr create --base main --head "$BRANCH" --title "中文标题" --body-file "$BODY"`，其中 `BODY` 指向已填好的 Markdown 文件。GitLab 创建相应 MR，填写相同内容。
4. 确认提交与验证过的 `TIP` 相同，合并条件满足后立即合并。GitHub 可用下方命令，`PR` 为刚创建的编号。GitLab 选择保留提交历史的合并方式。保留各里程碑提交，便于按原始提交核验。若出现冲突，解决后重新测试并更新正文，再合并。

```bash
gh pr merge "$PR" --merge --match-head-commit "$TIP" \
  --subject "fix(assets): 补全资源打包前的输入检查" \
  --body "在更新清单前验证全部输入目录，避免资源不齐时覆盖已有构建。"
```

## 4. 验证合并并清理

先确认平台标记为已合并，再从主工作区拉取远端分支。`git merge-base --is-ancestor` 返回 0 才说明工作分支末端提交已进入主分支历史。未通过时保留分支和 worktree 排查，不要强删。

清理前检查 `git -C "$TREE" status --short --ignored`。被忽略的资源、上游检出和本机环境也会随 worktree 移除，先妥善保留仍需使用的文件。仅清理本次方案创建且已合并的内容。

```bash
cd "$ROOT"
(
  set -eu
  test "$(git branch --show-current)" = main
  git fetch --prune origin
  git merge-base --is-ancestor "$TIP" origin/main
  test "$(git rev-parse "$BRANCH")" = "$TIP"
  test -z "$(git -C "$TREE" status --porcelain)"
  git merge --ff-only origin/main
  git merge-base --is-ancestor "$TIP" main
  remote=$(git ls-remote --heads origin "refs/heads/$BRANCH")
  if test -n "$remote"; then
    test "$(echo "$remote" | cut -f1)" = "$TIP"
    git push --force-with-lease="refs/heads/$BRANCH:$TIP" origin ":refs/heads/$BRANCH"
  fi
  git worktree remove "$TREE"
  git branch -d "$BRANCH"
  git fetch --prune origin
  git merge --ff-only origin/main
  test "$(git rev-parse main)" = "$(git rev-parse origin/main)"
  test -z "$(git branch --list "$BRANCH")"
  test ! -e "$TREE"
  git worktree list
  git branch -a
  git status --short --branch
)
```

远端删除使用带预期提交的租约，避免误删他人新推送的提交。存在多个已合并分支时逐一核验、逐一清理，保留其他并行方案。最后确认本地 `main` 与远端一致、工作区干净，本次分支和 worktree 均无残留。

## 里程碑

一批相关的 PR 全部合入，并且[全量检查](testing.md#全量检查)在合入后的 `main` 上通过，就算完成一个里程碑。它与上面分支内的小里程碑不同：小里程碑是一次提交，这里是一个可以拿来试玩的版本。

1. 事先定下这一批包含哪些 PR 和合入顺序。改玩法不用递增联机的协议版本号，新旧构建靠[引擎指纹](online.md#版本不同时)区分。
2. 全部合入后，在 `main` 末端运行全量检查，加上 `--expect dist`，并跑一遍与这批改动对应的专项，例如普查或逐帧画面核对。失败就修好再验，不带着失败结束里程碑。
3. 从 `main` 末端重建网页产物供试玩：`python tools/build_engine.py --release`，改过打包脚本时再按[资源说明](resources.md)重新打包。`target/builds.json` 应写着这个提交、在 `main` 上、没有未提交的改动。
4. 用这份产物冒烟，五个版本各走一遍下表。用正式构建和真实 Chrome，从标题画面起只用按键和鼠标，不改血量。哪一格没过就修好，重新构建后再走。

   | 步骤 | 走到哪里算通过 |
   | --- | --- |
   | 主菜单 | 标题进模式选择，再退回标题 |
   | 对战 1 对 1 | 按键控制的是自己的角色，打到结算，回到对局选项 |
   | 闯关第一关 | 打过第一个有敌人的小节。ver3 开头两小节只有规则牌和倒数，不算 |
   | 混战 | 打到结算，回到布阵页 |
   | 淘汰赛 | 单人和双人各打完一场，回到对阵表 |
   | 演示 | 看到结算，按攻击回到模式选择 |
   | 控制设置 | 打开后取消，改一个键位保存并确认生效，再恢复默认 |

   输赢不影响通过，但要记下来。改动涉及按键归属时，加跑[逐场景截图](testing.md#逐场景截图)的 `seats`。
5. 写下这个里程碑的记录，依次包含：

   | 部分 | 内容 |
   | --- | --- |
   | 提交号与构建 | 试玩产物所用的 `main` 提交、构建方式，例如有没有经过 `wasm-opt` |
   | 包含的 PR | 编号和一句话说明，改了玩法的单独标出 |
   | 冒烟表 | 步骤乘版本，每格写通过与否和输赢，下面注明每步实际做了什么 |
   | 可疑但查明正常的 | 看着像缺陷、对照数据或原版后确认无误的画面，写明依据，免得下次重查 |
   | 已知问题 | 已经确认、还没有修的，以及决定不改的。冒烟发现的小问题也写在这里，修好后补上提交号 |
   | 没有覆盖的 | 这次没有测的内容、所用的随机种子。长期没有覆盖的见[已知未覆盖的范围](testing.md#已知未覆盖的范围) |
   | 怎样重跑 | 命令、所需的检出和大约耗时，以及截图放在哪里 |

记录里的截图来自游戏资源，和记录一起留在仓库外。试玩中发现的问题进入下一批，不在已完成的里程碑上补改。

### 已完成的里程碑

每完成一个就加一行，提交号是试玩产物所用的 `main` 提交。完整记录留在仓库外，文件名是 `<里程碑>-<提交>.md`，冒烟表、可疑画面和重跑方法都在里面，向维护执行机的人索取。

| 里程碑 | 提交 | 包含的 PR | 冒烟 |
| --- | --- | --- | --- |
| M1 | `3447296` | [114](https://github.com/occcat/lf2-web/pull/114) 及之前合入的全部 | 2026-12-25，五个版本 35 格全部通过 |
| M2 | `5b8fcc3` | M1 之后合入的 11 个，见下表 | 2026-12-26，38 格全部通过：同样的 35 格，另加千代转生、眩晕不冒烟、带电脑队友打到出口各一格 |
| M3 | `3c19ad5` | M2 之后合入的 12 个，见下表 | 2026-12-26，41 格全部通过：同样的 38 格，另加鼬的月读等不到信号、Rudolf 变成别人再变回来、缺资源文件时的提示各一格 |

M2 包含：

| 类别 | PR |
| --- | --- |
| 玩法改按原版 | [107](https://github.com/occcat/lf2-web/pull/107) 抓人站位、飞行物带人、千代转生与新生成的物体，[109](https://github.com/occcat/lf2-web/pull/109) 烟、碎片与弓箭手后退，[116](https://github.com/occcat/lf2-web/pull/116) 朝左散开、射手近身出拳与 Jan 的治疗，[117](https://github.com/occcat/lf2-web/pull/117) 速度没有上限 |
| 卡关的兜底 | [108](https://github.com/occcat/lf2-web/pull/108) 体力为 0 的敌人停在界外，[120](https://github.com/occcat/lf2-web/pull/120) 电脑队友拖住关卡 |
| 联机 | [113](https://github.com/occcat/lf2-web/pull/113) 握手时比较引擎指纹和玩法数据 |
| 画面与网页 | [118](https://github.com/occcat/lf2-web/pull/118) 快捷开局的文字，[121](https://github.com/occcat/lf2-web/pull/121) 高刷补帧只连接同一个对象 |
| 检查工具 | [115](https://github.com/occcat/lf2-web/pull/115) 普查先确认按键走得到，[119](https://github.com/occcat/lf2-web/pull/119) 总览图不随线程快慢变化 |

M3 包含：

| 类别 | PR |
| --- | --- |
| 动不了和卡关的兜底 | [123](https://github.com/occcat/lf2-web/pull/123) 已经在地上的人不再一直着火或翻滚，[129](https://github.com/occcat/lf2-web/pull/129) 鼬等不到月读的信号时站起来，[131](https://github.com/occcat/lf2-web/pull/131) 两个己方角色互抢体力为 0 的敌人 |
| 画面与数据 | [130](https://github.com/occcat/lf2-web/pull/130) Rudolf 变回来后恢复原色，[122](https://github.com/occcat/lf2-web/pull/122) 人物没有写走跑速度时的缺省值 |
| 联机与网页 | [127](https://github.com/occcat/lf2-web/pull/127) 下载失败和有人退出时写明原因，[133](https://github.com/occcat/lf2-web/pull/133) 准备区里紧接着的两次改动都生效 |
| 检查工具 | [125](https://github.com/occcat/lf2-web/pull/125) 傀儡攻击前先等靶子站好，[126](https://github.com/occcat/lf2-web/pull/126) 闯关截图拍到只有几拍的小节，[132](https://github.com/occcat/lf2-web/pull/132) 绘制对照重新可用 |
| 文档 | [124](https://github.com/occcat/lf2-web/pull/124) 按 M2 更新玩法、测试与工作流，[128](https://github.com/occcat/lf2-web/pull/128) 端口被占用时换端口 |

M3 的检查。除另外注明的以外，都在 `3c19ad5` 上做：

- **全量检查**：18 项没有失败，有 7 处因为执行机缺少背景音乐和外部对照而跳过，也就是没有比较过。
- **完整普查**：447 个任务没有失败，没有发现新的移植错误。招式 20.8 万局没有执行异常，伤害和命中与 M2 逐局相同，只有凯特三版的 210 局收招时间变了。
- **闯关停住的局**：单人 639 局里有 148 局停在同一小节。普查一直给玩家回血，打不过的仗会一直打下去；[不回血重放](gameplay-tests.md#闯关)后只剩 10 局，都是已知情形。7 局在 ver3 的音乐盒关，要等待或按 F9；3 局在 ntsd 的 1-1，敌人躺着，脚本打不中，真人打得到。
- **三个上限**：放开[落地](original-parity.md#已经在地上的人不会一直等落地)、[界外](original-parity.md#关卡推进)和[没有人受伤](original-parity.md#电脑队友拖住关卡)的上限重跑，每轮 3820 局，没有误伤。前两条量在 `2d2fca5`，玩法代码相同。
- **逐帧画面核对**：五版共 10646 局，与原版绘制规则不符的 0 处，同一帧画面与 M2 没有不同。
- **带丢包的回滚对打**：同一台 Windows 电脑上，网页引擎对原生引擎，双向各丢 25% 的包。456 局、约 64 万个已确认帧和 17 万个画面全部相同。其中 216 局专门摆出 PR 123、129、130、131 的局面，每一种都有回滚正好跨过规则生效的那一帧。故意让快照漏掉其中一项时，除贴图编号偏移外每局都报不同步；漏掉偏移的 15 局报了 9 局，其余回滚重放时又恰好清零，结果相同。

**已知问题**

- M1：ver2 的快捷开局写「森林第一关」，进去是海滩。已在 PR 118 修复。
- M2：ver2 的 4-8 有电脑代打时仍可能停留很久。剩下的龙都在场内，真人打得到，只是电脑不打体力为 0 的对象。
- M2：联机回滚前后，同一位置在两条时间线上恰好放过同样多的对象时，补帧仍可能连到另一个对象，只影响两帧的平滑。
- M3：ver3 的 3-1 第 45 小节，99 号首领可能站到右边界外，玩家够不着。带回血辅助走到这里的 41 局里有 1 局始终打不到。先不改，等不回血的对局里也出现再加兜底。
- M3：ver2 的「隐藏关 5-7」（神兽战）约十次有一次过不了关，只能按 F4 退出。首领「急冻鸟」本来就打不到，要等宝箱放出的快龙俯冲下来把它打倒，快龙只来一次。它俯冲的那几帧里如果什么都没碰到，例如玩家正躺在地上，就打不出这一下，首领从此不会倒。在 M2 的 `5b8fcc3` 上量过，等到快龙的 63 局里有 6 局这样，M3 没有处理。用原版的代码逐帧对照过，原版同样会卡。留到下一批加兜底。
- M3：ver1 最后几个首领战里，成片的人会被冰光束冻住 10 秒以上，5-6 最多。不影响过关，[与原版相同](original-parity.md#命中停顿有上限)，不改。
- M3：下面几处已经查明与原版不同，留到下一批。主人倒下后，分身跟着倒下，原版让分身继续战斗。简单难度下，敌人起身时有无敌时间，原版没有。防住迎面砸来的石头、箱子后，它照原速飞过去，原版减到四成。

**没有覆盖的**，长期没有覆盖的另见[已知未覆盖的范围](testing.md#已知未覆盖的范围)

- 三次冒烟都不含流畅度、声音、触屏、联机、桌面端、打完整届的淘汰赛和后面的关卡，也都只跑了随机种子 1。
- M2：冒烟里没有遇到卡关的兜底，由 PR 108 和 120 各自的用例与普查保证。没有重跑各席位的按键归属。
- M2：PR 107 去掉了几个重复的音效，只核对了请求，没有听过。涉及凯特三版的 310、401 号和忍者版的 201、214、514 号。
- M2：真人多人联机时的电脑队友兜底，只由合成用例保证。
- M3：冒烟没有专门摆出一直着火或翻滚、互抢体力为 0 的敌人这两种局面，由 PR 123 和 131 各自的用例与普查保证。
- M3：冒烟新加的三格各只在一个版本里做。月读那格用按键摆出信号没来的局面，没有见过电脑控制的鼬自己遇到。Rudolf 只试了 ver3 的一条变身路线。
- M3：五项[外部对照](testing.md#真实资源测试)没有在 `3c19ad5` 上跑，执行机没有对照目录。
- M3：PR 93 之后的改动都没有在 Linux 上编译和测试过，要等用户下次触发 CI。
