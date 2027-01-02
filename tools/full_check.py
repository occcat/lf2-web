#!/usr/bin/env python3
"""检查当前检出。手动 CI 的三个作业也调用本脚本，两边运行同一套步骤。

    python tools/full_check.py                    依次运行 CI 的三个作业
    python tools/full_check.py all                再加上需要本机 dist/ 的测试
    python tools/full_check.py checks desktop     只运行部分作业
    python tools/full_check.py rust-test          只运行某个步骤
    python tools/full_check.py --no-lint          跳过 rustfmt 与 clippy
    python tools/full_check.py --list             列出作业与步骤

某一步失败后仍会运行其余步骤，最后汇总。有失败时退出码为 1。
因缺少资源而没有比较的内容单独列出，不算通过。--expect 声明资源应当存在，此时缺少就算失败。
"""
import argparse
from dataclasses import dataclass, field
import filecmp
import locale
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from typing import Callable, Union

from console import use_utf8_output

ROOT = Path(__file__).resolve().parents[1]
GROUPS = {
    "checks": "快速检查",
    "desktop": "桌面端检查",
    "wasm": "纯 Rust Wasm 与桌面端编译检查",
    "assets": "需要本机 dist/ 的测试",
}
CI_GROUPS = ("checks", "desktop", "wasm")
# 用例缺少这些资源时打印 SKIPPED[名称]，见 lf2-testkit 的 report_skipped。
RESOURCES = {"dist": "dist/ 的 cas 与 manifests", "bgm": "dist/bgm 的背景音乐", "oracle": "LF2_ORACLE_DIR 的外部对照"}
SKIPPED = re.compile(r"SKIPPED\[(\w+)\]: (.+)")
WASM = ("-p", "lf2-wasm", "--target", "wasm32-unknown-unknown", "--locked")
DENY_WARNINGS = ("--", "-D", "warnings")
INSPECT_WASM = """
const fs = require("fs");
for (const p of ["dist/lf2_kate.wasm", "target/qa/qa.wasm"]) {
  const m = new WebAssembly.Module(fs.readFileSync(p));
  console.log(p, "imports:", WebAssembly.Module.imports(m).length, "exports:", WebAssembly.Module.exports(m).length);
}
"""
# 失败时摘录的行，每处多带几行上下文。
TROUBLE = re.compile(
    r"^test .* FAILED$|^error(\[|:)|panicked at|^(FAIL|ERROR): |^\s*✖ |^\s*not ok |^Diff in |: first mismatch")
CONTEXT_LINES, TROUBLE_LINES, TAIL_LINES = 4, 60, 20
CARGO_RESULT = re.compile(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored")
NODE_RESULT = re.compile(r"^(?:ℹ|#) (pass|fail|skipped) (\d+)$")


class StepFailed(Exception):
    """当前步骤没有通过，原因写在消息里。"""


class NothingToRun(Exception):
    """缺少资源，整个步骤都没有运行。输出里已有 SKIPPED 说明。"""


Action = Union[tuple[str, ...], Callable[["Runner"], None]]


@dataclass(frozen=True)
class Step:
    name: str
    title: str
    group: str
    actions: tuple[Action, ...]
    lint: bool = False
    needs: str = ""  # 前置步骤失败时跳过，避免拿上一次的产物得出结论


@dataclass
class Result:
    step: Step
    status: str  # 通过、有跳过（缺少资源）、失败或未运行（前置步骤没有通过）
    seconds: float = 0.0
    reason: str = ""
    lines: list[str] = field(default_factory=list)

    @property
    def troubled(self) -> bool:
        return self.status in ("失败", "未运行")

    @property
    def skipped(self) -> list[tuple[str, str]]:
        """因缺少资源而没有比较的内容，按出现顺序去重。"""
        return list(dict.fromkeys(match.groups() for line in self.lines
                                  if not line.startswith("$ ") and (match := SKIPPED.search(line))))


# --- 步骤 --------------------------------------------------------------------------------------

def matching(*patterns: str) -> list[str]:
    paths = sorted(path.relative_to(ROOT).as_posix() for pattern in patterns for path in ROOT.glob(pattern))
    if not paths:
        raise StepFailed(f"没有匹配 {'、'.join(patterns)} 的文件")
    return paths


def check_toolchain(run: "Runner") -> None:
    pinned = re.search(r'^channel = "(.+)"$', (ROOT / "rust-toolchain.toml").read_text(encoding="utf-8"), re.M)
    workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    used = re.search(r"^  RUST_TOOLCHAIN: '(.+)'$", workflow, re.M)
    if not pinned or not used or pinned[1] != used[1]:
        raise StepFailed(f"rust-toolchain.toml 为 {pinned and pinned[1]}，工作流为 {used and used[1]}")
    run.say(f"两处均为 {pinned[1]}")


def check_ignore_rules(run: "Runner") -> None:
    if tracked := run.output("git", "ls-files", "--cached", "--ignored", "--exclude-standard"):
        raise StepFailed(f"以下文件应被忽略却已跟踪：\n{tracked}")
    # 本机的 target 可能是符号链接，git 会拒绝检查链接后面的路径，因此在空仓库里核对规则本身。
    with tempfile.TemporaryDirectory() as scratch:
        run.command("git", "init", "-q", scratch)
        shutil.copy(ROOT / ".gitignore", scratch)
        for path in (".worktree/probe", "resources/", "dist/", "target/", ".env"):
            run.command("git", "-C", scratch, "-c", "core.excludesFile=", "check-ignore", path)


def test_node(run: "Runner") -> None:
    run.command("node", "--test", *matching("tests/*.test.cjs"))


def check_node_syntax(run: "Runner") -> None:
    scripts = matching("relay/*.mjs", "tests/qa_*.cjs", "tools/*.cjs", "crates/*/*.cjs")
    for script in ["web/lf2_loader.js", "web/assets.js", "web/share.js", "web/direct.js", "web/online.js", "web/gamepads.js", *scripts]:
        run.command("node", "--check", script)


def check_artifacts(run: "Runner") -> None:
    for source, built in (*((name, name) for name in ("index.html", "app.webmanifest", "assets.js", "share.js", "direct.js", "online.js", "gamepads.js")), ("lf2_loader.js", "lf2_kate.js")):
        if not filecmp.cmp(ROOT / "web" / source, ROOT / "dist" / built, shallow=False):
            raise StepFailed(f"dist/{built} 与 web/{source} 不同")
    for script in ("dist/lf2_kate.js", "target/qa/qa.cjs", "target/qa/qa_skills.cjs"):
        run.command("node", "--check", script)
    run.command("node", "-e", INSPECT_WASM)
    if run.output("git", "diff") != run.diff_before:
        raise StepFailed("构建改动了已跟踪的文件，用 git diff 查看")


def find_dist() -> Union[Path, None]:
    """与 lf2-testkit 相同的查找规则，在 worktree 里也能找到主工作区的 dist/。"""
    named = os.environ.get("LF2_DIST_DIR")
    candidates = [Path(named)] if named else [folder / "dist" for folder in (ROOT, *ROOT.parents)]
    return next((path for path in candidates if (path / "cas").is_dir() and (path / "manifests").is_dir()), None)


def test_online_rules(run: "Runner") -> None:
    dist = find_dist()
    if not dist:
        run.say("SKIPPED[dist]: 联机规则（找不到含 cas/ 与 manifests/ 的 dist/）")
        raise NothingToRun
    # 只构建 QA 引擎。单独运行 assets 作业时，既不用旧的产物，也不改写 dist/。
    run.command(sys.executable, "tools/build_engine.py", "--release", "--qa", "--no-web")
    for script in ("tests/qa_online.cjs", "tests/qa_rollback.cjs"):
        run.command("node", script, env={"LF2_DIST_DIR": str(dist.resolve())})


def test_real_assets(run: "Runner") -> None:
    dist = find_dist()
    if not dist:
        run.say("SKIPPED[dist]: 全部真实资源测试（找不到含 cas/ 与 manifests/ 的 dist/）")
        raise NothingToRun
    run.say(f"使用 {dist}")
    run.command("cargo", "test", "--workspace", "--release", "--locked", "--no-fail-fast", "--", "--ignored")


STEPS = (
    Step("toolchain", "核对两处工具链版本一致", "checks", (check_toolchain,)),
    Step("ignore", "检查忽略规则与已跟踪文件", "checks", (check_ignore_rules,)),
    Step("python-syntax", "检查 Python 语法", "checks", ((sys.executable, "-m", "compileall", "-q", "tools", "tests"),)),
    Step("python-test", "运行 Python 单元测试", "checks",
         ((sys.executable, "-m", "unittest", "discover", "-s", "tests", "-v"),)),
    Step("node-test", "运行网页脚本与工具的单元测试", "checks", (test_node,)),
    Step("node-syntax", "检查 JavaScript 语法", "checks", (check_node_syntax,)),
    Step("relay", "测试联机中继", "checks", (
        ("npm", "ci", "--prefix", "relay", "--ignore-scripts", "--no-audit", "--no-fund"),
        ("npm", "test", "--prefix", "relay"))),
    Step("fmt", "检查 Rust 排版", "checks", (("cargo", "fmt", "--all", "--", "--check"),), lint=True),
    Step("clippy", "检查 Rust 工作区 clippy", "checks",
         (("cargo", "clippy", "--workspace", "--exclude", "lf2-desktop", "--all-targets", "--locked", *DENY_WARNINGS),),
         lint=True),
    # 不加 --no-fail-fast 时，一个 crate 失败后排在它后面的 crate 都不会运行。
    Step("rust-test", "运行 Rust 工作区单元测试", "checks",
         (("cargo", "test", "--workspace", "--exclude", "lf2-desktop", "--locked", "--no-fail-fast"),)),
    # lf2-desktop 在 Linux 上需要 ALSA 开发库，因此单独成组。
    Step("desktop-clippy", "检查桌面端 clippy", "desktop",
         (("cargo", "clippy", "-p", "lf2-desktop", "--all-targets", "--locked", *DENY_WARNINGS),), lint=True),
    Step("desktop-test", "运行桌面端单元测试", "desktop",
         (("cargo", "test", "-p", "lf2-desktop", "--locked", "--no-fail-fast"),)),
    # 构建脚本内部的 cargo 调用不带 --locked，先确认锁文件无需更新。
    Step("lockfile", "核对 Cargo.lock", "wasm",
         (("cargo", "fetch", "--locked", "--target", "wasm32-unknown-unknown"),)),
    Step("wasm-clippy", "检查 wasm32 目标 clippy（生产与 QA）", "wasm", (
        ("cargo", "clippy", *WASM, *DENY_WARNINGS),
        ("cargo", "clippy", *WASM, "--features", "qa", *DENY_WARNINGS)), lint=True),
    Step("build", "编译 Wasm（生产与 QA）并检查桌面端", "wasm",
         ((sys.executable, "tools/build_engine.py", "--release", "--qa", "--desktop-check"),)),
    Step("artifacts", "验证网页、加载器、QA 垫片与 Wasm 模块", "wasm", (check_artifacts,), needs="build"),
    Step("golden", "对拍原生与 Wasm 的黄金哈希", "wasm", (("node", "tools/qa_golden.cjs"),), needs="build"),
    Step("online-rules", "逐帧比较联机的两端", "assets", (test_online_rules,)),
    Step("real-assets", "运行需要游戏资源的 Rust 测试", "assets", (test_real_assets,)),
)


def select(names: list[str], lint: bool, steps: tuple[Step, ...] = STEPS) -> list[Step]:
    """按作业名或步骤名挑选，保持固定顺序。不指定时与 CI 相同，all 表示全部。

    前置步骤一并选中，否则单独检查产物时，看到的是上一次甚至另一个提交编译的文件。
    """
    names = [*GROUPS] if "all" in names else names or [*CI_GROUPS]
    names = [*names, *(step.needs for step in steps if step.name in names)]
    return [step for step in steps if (step.group in names or step.name in names) and (lint or not step.lint)]


# --- 运行 --------------------------------------------------------------------------------------

def decode(raw: bytes) -> str:
    """子进程多数输出 UTF-8，少数在 Windows 上使用系统代码页。"""
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError:
        return raw.decode(locale.getpreferredencoding(False), errors="replace")


def stop_tree(process: subprocess.Popen) -> None:
    """连同子进程一起结束，例如 cargo 启动的测试程序。"""
    if os.name == "nt":
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(process.pid)], capture_output=True, check=False)
    else:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


class Runner:
    """依次运行步骤，把输出写到控制台或日志，并在每一步后刷新摘要。"""

    def __init__(self, log: Union[Path, None] = None, summary: Union[Path, None] = None, minutes: float = 30,
                 expected: tuple[str, ...] = ()):
        self.log = log.open("w", encoding="utf-8", newline="\n") if log else None
        self.summary = summary
        self.step_seconds = minutes * 60
        self.expected = expected
        self.steps: list[Step] = []
        self.on_github = os.environ.get("GITHUB_ACTIONS") == "true"
        self.lines: list[str] = []
        self.deadline = 0.0
        self.started = time.time()
        self.header: list[str] = []
        self.diff_before = ""

    def say(self, text: str) -> None:
        """步骤自身的输出。有日志文件时控制台只留进度。"""
        for line in text.splitlines():
            self.lines.append(line)
            print(line, file=self.log or sys.stdout, flush=True)

    def progress(self, text: str) -> None:
        print(text, flush=True)
        if self.log:
            print(text, file=self.log, flush=True)

    def spawn(self, command: tuple[str, ...], env: Union[dict[str, str], None] = None, **options) -> subprocess.Popen:
        program = shutil.which(command[0])
        if not program:
            raise StepFailed(f"找不到 {command[0]}，请先安装并加入 PATH")
        # 多份检出共用编译目录时，Cargo 会把另一份代码的测试程序当成最新的，得出假的通过。
        env = {**os.environ, "CARGO_TARGET_DIR": str(ROOT / "target"), **(env or {})}
        return subprocess.Popen([program, *command[1:]], cwd=ROOT, env=env, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, start_new_session=os.name != "nt", **options)

    def output(self, *command: str) -> str:
        process = self.spawn(command, stderr=subprocess.DEVNULL)
        text = decode(process.communicate()[0]).strip()
        if process.returncode:
            raise StepFailed(f"{' '.join(command)} 退出码为 {process.returncode}")
        return text

    def command(self, *command: str, env: Union[dict[str, str], None] = None) -> None:
        shown = " ".join(command) if len(" ".join(command)) < 200 else " ".join(command)[:200].split("\n")[0] + "…"
        self.say(f"$ {shown.strip()}")
        process = self.spawn(command, env, stderr=subprocess.STDOUT)
        timed_out = threading.Event()

        def expire():
            timed_out.set()
            stop_tree(process)

        timer = threading.Timer(max(0.0, self.deadline - time.time()), expire)
        timer.start()
        try:
            for raw in process.stdout:
                self.say(decode(raw).rstrip("\r\n") or " ")
            code = process.wait()
        except BaseException:
            stop_tree(process)
            raise
        finally:
            timer.cancel()
            process.stdout.close()
        if timed_out.is_set():
            raise StepFailed(f"超过 {self.step_seconds / 60:g} 分钟，已终止")
        if code:
            raise StepFailed(f"{shown.strip()} 退出码为 {code}")

    def run_step(self, step: Step) -> Result:
        self.lines, start = [], time.time()
        self.deadline = start + self.step_seconds
        try:
            for action in step.actions:
                if callable(action):
                    action(self)
                else:
                    self.command(*action)
        except NothingToRun:
            pass
        except (StepFailed, OSError) as error:
            return Result(step, "失败", time.time() - start, str(error), self.lines)
        result = Result(step, "通过", time.time() - start, "", self.lines)
        if result.skipped:
            result.status, result.reason = "有跳过", f"{len(result.skipped)} 处因缺少资源而跳过"
        if absent := sorted({what for what, _ in result.skipped if what in self.expected}):
            result.status, result.reason = "失败", f"声明应当存在的资源缺失或不一致：{'、'.join(absent)}"
        return result

    def run(self, steps: list[Step]) -> list[Result]:
        results: list[Result] = []
        self.steps = steps
        self.save(results)
        for index, step in enumerate(steps, 1):
            if any(r.step.name == step.needs and r.troubled for r in results):
                result = Result(step, "未运行", reason=f"{step.needs} 没有通过")
            else:
                self.progress(f"{'::group::' if self.on_github else ''}[{index}/{len(steps)}] {step.name} {step.title}")
                result = self.run_step(step)
                if self.on_github:
                    print("::endgroup::", flush=True)
            results.append(result)
            self.progress(describe(result))
            if self.on_github and result.status == "失败":
                print(f"::error title={step.title}::{result.reason.splitlines()[0]}", flush=True)
            self.save(results)
        return results

    def save(self, results: list[Result]) -> None:
        if self.summary:
            self.summary.write_text(self.report(results), encoding="utf-8", newline="\n")

    def report(self, results: list[Result]) -> str:
        total = len(self.steps)
        failed = [r for r in results if r.troubled]
        skipped = [f"  [{what}] {note}" for result in results for what, note in result.skipped]
        if len(results) < total:
            verdict = f"进行中，已完成 {len(results)}/{total}" + (f"，其中 {len(failed)} 项未通过" if failed else "")
        elif failed:
            verdict = f"未通过，{len(failed)}/{total} 项有问题"
        else:
            verdict = f"没有失败，但有 {len(skipped)} 处因缺少资源而跳过" if skipped else f"全部通过，共 {total} 项"
        text = [f"结论：{verdict}", *self.header, f"用时：{spell(time.time() - self.started)}", ""]
        text += [describe(result) for result in results]
        if skipped:
            text += ["", "因缺少资源而跳过，没有比较：", *skipped]
        if any(step.group == "checks" for step in self.steps) and all(step.group != "assets" for step in self.steps):
            text += ["", "不含需要游戏资源的测试，有 dist/ 的机器可另外运行 assets 作业。"]
        for result in results:
            if result.status == "失败":
                text += ["", f"—— {result.step.name} 失败：{result.reason}", *excerpt(result.lines)]
        return "\n".join(text) + "\n"

    def close(self) -> None:
        if self.log:
            self.log.close()


# --- 汇总 --------------------------------------------------------------------------------------

def spell(seconds: float) -> str:
    return f"{seconds:.1f} 秒" if seconds < 60 else f"{int(seconds) // 60} 分 {int(seconds) % 60} 秒"


def tally(lines: list[str]) -> str:
    """从 cargo test、unittest 与 node --test 的输出里汇总用例数。"""
    passed = failed = ignored = skipped = 0
    for line in lines:
        if match := CARGO_RESULT.match(line):
            passed, failed, ignored = passed + int(match[1]), failed + int(match[2]), ignored + int(match[3])
        elif match := NODE_RESULT.match(line):
            count = int(match[2])
            passed += count * (match[1] == "pass")
            failed += count * (match[1] == "fail")
            skipped += count * (match[1] == "skipped")
        elif match := re.match(r"^Ran (\d+) tests? in ", line):
            passed += int(match[1])
        elif match := re.match(r"^(?:OK|FAILED) \((.+)\)$", line):
            counts = dict(part.split("=") for part in match[1].split(", "))
            bad = int(counts.get("failures", 0)) + int(counts.get("errors", 0))
            passed, failed = passed - bad - int(counts.get("skipped", 0)), failed + bad
            skipped += int(counts.get("skipped", 0))
    if not (passed or failed or ignored or skipped):
        return ""
    return f"{passed} 通过，{failed} 失败" + f"，{ignored} 忽略" * bool(ignored) + f"，{skipped} 跳过" * bool(skipped)


def describe(result: Result) -> str:
    details = [part for part in (tally(result.lines), result.reason.splitlines()[0] if result.reason else "") if part]
    took = "" if result.status == "未运行" else f" {spell(result.seconds)}"
    return f"[{result.status}] {result.step.name} {result.step.title}{took}" + "".join(f"；{part}" for part in details)


def excerpt(lines: list[str]) -> list[str]:
    """出错的行与它们的上下文，再加上结尾几行。"""
    keep: set[int] = set()
    for index, line in enumerate(lines):
        if len(keep) < TROUBLE_LINES and TROUBLE.search(line):
            keep.update(range(index, min(index + CONTEXT_LINES, len(lines))))
    keep.update(range(max(0, len(lines) - TAIL_LINES), len(lines)))
    shown, previous = [], -1
    for index in sorted(keep):
        if index != previous + 1:
            shown.append("  …")
        shown.append("  " + lines[index][:300])
        previous = index
    return shown


def version(run: Runner, *command: str) -> str:
    try:
        return run.output(*command)
    except StepFailed:
        return f"没有 {command[0]}"


def main(argv: Union[list[str], None] = None) -> int:
    use_utf8_output()
    choices = ["all", *GROUPS, *(step.name for step in STEPS)]
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("names", nargs="*", metavar="作业或步骤", help="默认运行 CI 的三个作业，all 表示全部")
    parser.add_argument("--no-lint", action="store_true", help="跳过 rustfmt 与 clippy")
    parser.add_argument("--list", action="store_true", help="列出作业与步骤后退出")
    parser.add_argument("--log", type=Path, help="把完整输出写到这个文件，控制台只显示进度")
    parser.add_argument("--summary", type=Path, help="把结果摘要写到这个文件，每一步后刷新")
    parser.add_argument("--step-minutes", type=float, default=30, help="单个步骤的时限，默认 30 分钟")
    parser.add_argument("--expect", default="", metavar="资源",
                        help=f"声明这些资源应当存在，缺少时算失败，用逗号分隔：{'、'.join(RESOURCES)}")
    args = parser.parse_args(argv)
    expected = tuple(filter(None, args.expect.split(",")))
    if unknown := [name for name in expected if name not in RESOURCES]:
        parser.error(f"没有名为 {'、'.join(unknown)} 的资源，可用 {'、'.join(RESOURCES)}")
    if unknown := [name for name in args.names if name not in choices]:
        parser.error(f"没有名为 {'、'.join(unknown)} 的作业或步骤，可用 --list 查看")
    steps = select(args.names or ["all"] * args.list, not args.no_lint)
    if args.list:
        for group, title in GROUPS.items():
            print(f"{group}  {title}")
            for step in steps:
                if step.group == group:
                    print(f"  {step.name:<15} {step.title}")
        return 0
    if not steps:
        parser.error("没有要运行的步骤")

    # 被终止时也要走到结束子进程的那一步。
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    runner = Runner(args.log, args.summary, args.step_minutes, expected)
    try:
        runner.diff_before = runner.output("git", "diff")
        dirty = "（工作区有未提交的改动）" if runner.output("git", "status", "--porcelain") else ""
        runner.header = [
            f"提交：{runner.output('git', 'log', '-1', '--format=%h %s')}{dirty}",
            f"环境：{platform.platform()}，Python {platform.python_version()}，"
            f"Node {version(runner, 'node', '--version')}，{version(runner, 'rustc', '--version')}",
        ]
        for line in runner.header:
            runner.progress(line)
        results = runner.run(steps)
        runner.progress("\n" + runner.report(results))
    except KeyboardInterrupt:
        runner.progress("已中断，没有结论")
        if args.summary:
            args.summary.write_text("结论：未完成，检查被中断\n", encoding="utf-8")
        return 130
    finally:
        runner.close()
    return 1 if any(result.troubled for result in results) else 0


if __name__ == "__main__":
    sys.exit(main())
