"""Step orchestration and reporting, with tiny Python commands in place of cargo and node."""
import contextlib
import io
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import full_check
from full_check import Runner, Step, StepFailed, excerpt, select, tally

WORKFLOW = (full_check.ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")


def python(name: str, code: str, **options) -> Step:
    return Step(name, f"标题 {name}", "checks", ((sys.executable, "-c", code),), **options)


class RunTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.log, self.summary = Path(scratch.name) / "full.log", Path(scratch.name) / "summary.txt"
        self.console = io.StringIO()
        self.environment = mock.patch.dict(os.environ)
        self.environment.start()
        self.addCleanup(self.environment.stop)
        os.environ.pop("GITHUB_ACTIONS", None)

    def run_steps(self, *steps, log=True, minutes=1.0, expected=()):
        runner = Runner(self.log if log else None, self.summary, minutes, expected)
        with contextlib.redirect_stdout(self.console):
            results = runner.run(list(steps))
        runner.close()
        return results

    def test_a_failure_does_not_stop_the_remaining_steps(self):
        results = self.run_steps(
            python("first", "print('hello')"),
            python("broken", "import sys; print('error: boom'); sys.exit(3)"),
            python("last", "print('still here')"))
        self.assertEqual([r.status for r in results], ["通过", "失败", "通过"])
        self.assertIn("退出码为 3", results[1].reason)
        summary = self.summary.read_text(encoding="utf-8")
        self.assertTrue(summary.startswith("结论：未通过，1/3 项有问题\n"))
        self.assertIn("  error: boom", summary)
        self.assertIn("still here", self.log.read_text(encoding="utf-8"))
        self.assertNotIn("still here", self.console.getvalue())

    def test_output_goes_to_the_console_without_a_log(self):
        self.run_steps(python("only", "print('visible')"), log=False)
        self.assertIn("visible", self.console.getvalue())
        self.assertTrue(self.summary.read_text(encoding="utf-8").startswith("结论：全部通过，共 1 项\n"))

    def test_steps_that_need_a_failed_step_are_skipped(self):
        results = self.run_steps(python("build", "raise SystemExit(1)"), python("golden", "print(1)", needs="build"))
        self.assertEqual([r.status for r in results], ["失败", "未运行"])
        self.assertTrue(self.summary.read_text(encoding="utf-8").startswith("结论：未通过，2/2 项有问题\n"))
        # 单独运行时没有前置结果，照常执行。
        self.assertEqual([r.status for r in self.run_steps(python("golden", "print(1)", needs="build"))], ["通过"])

    def test_comparisons_left_out_are_not_reported_as_passed(self):
        note = "print('test a ... SKIPPED[oracle]: stage.dat (LF2_ORACLE_DIR is not set)')"
        results = self.run_steps(python("partial", f"{note}; {note}"), python("clean", "print(1)"))
        self.assertEqual([r.status for r in results], ["有跳过", "通过"])
        summary = self.summary.read_text(encoding="utf-8")
        self.assertTrue(summary.startswith("结论：没有失败，但有 1 处因缺少资源而跳过\n"))
        self.assertIn("\n  [oracle] stage.dat (LF2_ORACLE_DIR is not set)\n", summary)

    def test_missing_resources_fail_when_they_are_expected(self):
        def step(what):
            return python(what, f"print('SKIPPED[{what}]: something (absent)')")
        results = self.run_steps(step("dist"), step("bgm"), expected=("dist",))
        self.assertEqual([r.status for r in results], ["失败", "有跳过"])
        self.assertEqual(results[0].reason, "声明应当存在的资源缺失或不一致：dist")
        self.assertTrue(self.summary.read_text(encoding="utf-8").startswith("结论：未通过，1/2 项有问题\n"))

    def test_without_dist_the_asset_tests_are_left_out(self):
        assets = select(["assets"], lint=True)
        self.assertEqual([step.name for step in assets], ["online-rules", "real-assets"])
        with mock.patch.object(full_check, "find_dist", return_value=None):
            self.assertEqual([r.status for r in self.run_steps(*assets)], ["有跳过"] * 2)
            self.assertEqual([r.status for r in self.run_steps(*assets, expected=("dist",))], ["失败"] * 2)

    def test_a_command_can_be_given_variables_of_its_own(self):
        show = (sys.executable, "-c", "import os; print(os.environ.get('LF2_DIST_DIR'), 'CARGO_TARGET_DIR' in os.environ)")
        os.environ["LF2_DIST_DIR"] = "outer"
        result, = self.run_steps(Step("show", "", "checks", (lambda run: run.command(*show, env={"LF2_DIST_DIR": "inner"}), show)))
        self.assertEqual([line for line in result.lines if line.endswith("True")], ["inner True", "outer True"])

    def test_summary_shows_progress_until_the_last_step(self):
        seen = []
        peek = Step("peek", "查看摘要", "checks", (lambda run: seen.append(self.summary.read_text(encoding="utf-8")),))
        self.run_steps(python("bad", "raise SystemExit(1)"), peek)
        self.assertTrue(seen[0].startswith("结论：进行中，已完成 1/2，其中 1 项未通过\n"))

    def test_missing_program_and_failed_check_are_reported(self):
        def refuse(_run):
            raise StepFailed("两处不一致")
        results = self.run_steps(Step("absent", "", "checks", (("no-such-program-lf2",),)),
                                 Step("refuse", "", "checks", (refuse,)))
        self.assertEqual([r.reason for r in results], ["找不到 no-such-program-lf2，请先安装并加入 PATH", "两处不一致"])

    def test_a_hanging_step_is_stopped_with_its_children(self):
        code = ("import subprocess, sys; "
                "subprocess.run([sys.executable, '-c', 'import time; print(1, flush=True); time.sleep(60)'])")
        start = time.time()
        hung, after = self.run_steps(python("hang", code), python("after", "print(1)"), minutes=3 / 60)
        self.assertLess(time.time() - start, 30)
        self.assertEqual((hung.status, after.status), ("失败", "通过"))
        self.assertIn("已终止", hung.reason)

    def test_output_in_another_encoding_is_kept_readable(self):
        result, = self.run_steps(python("bytes", "import sys; sys.stdout.buffer.write(b'before\\n\\xff\\xfe\\nafter\\n')"))
        self.assertEqual(result.status, "通过")
        self.assertEqual((result.lines[1], result.lines[-1]), ("before", "after"))
        self.log.read_text(encoding="utf-8")

    def test_github_gets_groups_and_an_error_annotation(self):
        os.environ["GITHUB_ACTIONS"] = "true"
        self.run_steps(python("bad", "raise SystemExit(1)"), log=False)
        lines = self.console.getvalue().splitlines()
        self.assertEqual(lines[0], "::group::[1/1] bad 标题 bad")
        self.assertIn("::endgroup::", lines)
        self.assertTrue(any(line.startswith("::error title=标题 bad::") for line in lines))


class IgnoreRuleTests(unittest.TestCase):
    def check(self, rules, target_is_link=False):
        with tempfile.TemporaryDirectory() as scratch, mock.patch.object(full_check, "ROOT", Path(scratch)):
            (Path(scratch) / ".gitignore").write_text(rules, encoding="utf-8")
            subprocess.run(["git", "init", "-q", scratch], check=True)
            if target_is_link:
                (Path(scratch) / "target").symlink_to(tempfile.gettempdir(), target_is_directory=True)
            with contextlib.redirect_stdout(io.StringIO()):
                return Runner().run_step(Step("ignore", "", "checks", (full_check.check_ignore_rules,)))

    def test_a_missing_rule_is_noticed(self):
        rules = "/.worktree/\n/resources/\n/dist/\n/target/\n.env\n"
        self.assertEqual(self.check(rules).status, "通过")
        self.assertEqual(self.check(rules.replace("/dist/\n", "")).status, "失败")

    @unittest.skipIf(os.name == "nt", "创建符号链接需要额外权限")
    def test_a_linked_target_directory_is_accepted(self):
        self.assertEqual(self.check((full_check.ROOT / ".gitignore").read_text(encoding="utf-8"), True).status, "通过")


class ReportTests(unittest.TestCase):
    def test_counts_are_summed_for_every_test_runner(self):
        self.assertEqual(tally([
            "test result: ok. 230 passed; 0 failed; 12 ignored; 0 measured; 0 filtered out; finished in 1.00s",
            "test result: FAILED. 7 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.20s",
        ]), "237 通过，1 失败，12 忽略")
        self.assertEqual(tally(["Ran 52 tests in 3.1s", "", "OK"]), "52 通过，0 失败")
        self.assertEqual(tally(["Ran 9 tests in 1s", "FAILED (failures=1, errors=2, skipped=1)"]), "5 通过，3 失败，1 跳过")
        self.assertEqual(tally(["ℹ tests 5", "ℹ pass 4", "ℹ fail 0", "ℹ skipped 1"]), "4 通过，0 失败，1 跳过")
        self.assertEqual(tally(["# pass 4", "# fail 1"]), "4 通过，1 失败")
        self.assertEqual(tally(["Compiling lf2-core"]), "")

    def test_excerpt_shows_the_failure_and_the_ending(self):
        lines = [f"noise {i}" for i in range(200)]
        lines[50] = "thread 'a::b' panicked at crates/x.rs:1:2:"
        lines[51] = "left != right"
        shown = excerpt(lines)
        self.assertIn("  left != right", shown)
        self.assertEqual(shown[-1], "  noise 199")
        self.assertIn("  …", shown)
        self.assertLess(len(shown), 40)
        self.assertLess(len(excerpt(["error: x"] * 5000)), 100)


class TargetDirTests(unittest.TestCase):
    """编译目录固定在检出内，多份检出不会拿到彼此的产物。"""

    show = "import os; print(os.environ['CARGO_TARGET_DIR'])"

    def test_a_shared_target_directory_is_not_used(self):
        with mock.patch.dict(os.environ, CARGO_TARGET_DIR="/shared"):
            self.assertEqual(Runner().output(sys.executable, "-c", self.show), str(full_check.ROOT / "target"))

    def test_wasm_is_built_where_the_script_picks_it_up(self):
        program = f"import build_engine; build_engine.run_cmd([{sys.executable!r}, '-c', {self.show!r}])"
        output = subprocess.run([sys.executable, "-c", program], cwd=full_check.ROOT / "tools", check=True,
                                capture_output=True, encoding="utf-8",
                                env={**os.environ, "CARGO_TARGET_DIR": "/shared", "PYTHONIOENCODING": "utf-8"}).stdout
        self.assertEqual(output.splitlines()[-1], str(full_check.ROOT / "target"))


class DistTests(unittest.TestCase):
    def test_dist_is_found_like_the_rust_tests_find_it(self):
        with tempfile.TemporaryDirectory() as scratch, mock.patch.dict(os.environ):
            os.environ.pop("LF2_DIST_DIR", None)
            root = Path(scratch).resolve()
            nested = root / ".worktree" / "user" / "topic"
            for folder in (root / "dist/cas", root / "dist/manifests", nested / "dist"):
                folder.mkdir(parents=True)
            with mock.patch.object(full_check, "ROOT", nested):
                self.assertEqual(full_check.find_dist(), root / "dist")
                os.environ["LF2_DIST_DIR"] = str(nested / "dist")
                self.assertIsNone(full_check.find_dist())


class SelectionTests(unittest.TestCase):
    def test_jobs_and_steps_can_be_combined(self):
        names = [step.name for step in select(["golden", "desktop"], lint=True)]
        self.assertEqual(names, ["desktop-clippy", "desktop-test", "build", "golden"])
        self.assertEqual({step.group for step in select([], lint=True)}, set(full_check.CI_GROUPS))
        self.assertEqual(select(["all"], lint=True), list(full_check.STEPS))
        skipped = {step.name for step in full_check.STEPS} - {step.name for step in select(["all"], lint=False)}
        self.assertEqual(skipped, {"fmt", "clippy", "desktop-clippy", "wasm-clippy"})

    def test_steps_are_well_formed(self):
        names = [step.name for step in full_check.STEPS]
        self.assertEqual(len(names), len(set(names)))
        for position, step in enumerate(full_check.STEPS):
            self.assertIn(step.group, full_check.GROUPS)
            self.assertTrue(not step.needs or step.needs in names[:position], step.name)

    def test_unknown_names_are_refused(self):
        with contextlib.redirect_stderr(io.StringIO()) as stderr, self.assertRaises(SystemExit) as stop:
            full_check.main(["cheks"])
        self.assertEqual(stop.exception.code, 2)
        self.assertIn("cheks", stderr.getvalue())
        with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
            full_check.main(["assets", "--expect", "dits"])


class WorkflowTests(unittest.TestCase):
    """手动 CI 只准备环境，检查步骤全部来自脚本。"""

    def test_every_job_is_run_by_the_workflow_exactly_once(self):
        called = re.findall(r"python tools/full_check\.py (\S+)", WORKFLOW)
        self.assertEqual(sorted(called), sorted(full_check.CI_GROUPS))

    def test_the_workflow_has_no_steps_of_its_own(self):
        commands = re.findall(r"^\s+(?:run: )?((?:cargo|node|npm|git|python) .+)$", WORKFLOW, re.M)
        allowed = ("python tools/full_check.py ", "python -m pip install -r requirements.txt")
        self.assertEqual([command for command in commands if not command.startswith(allowed)], [])

    def test_only_a_person_can_start_it(self):
        triggers = re.search(r"^on:\n((?:  .*\n)+)", WORKFLOW, re.M)[1]
        self.assertEqual(re.findall(r"^  (\w+):", triggers, re.M), ["workflow_dispatch"])


if __name__ == "__main__":
    unittest.main()
