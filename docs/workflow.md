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

1. 在 worktree 对照 `git diff origin/main...HEAD` 列出受影响路径，按[分级计划](testing.md)测试。记录环境、命令、实际输出、耗时和未覆盖项。修复失败后重测。全量验证用[检查脚本](testing.md#全量检查)在远程执行机或本机完成。CI 只由用户本人触发，见[谁来运行](testing.md#谁来运行)。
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

每完成一个就加一行。提交号是试玩产物所用的 `main` 提交，补登记时它已经在 `main` 里。

| 里程碑 | 提交 | 全量检查 | 冒烟 |
| --- | --- | --- | --- |
| M1 | `3447296` | 没有失败 | 五个版本 35 格全部通过，2026-12-25 |
