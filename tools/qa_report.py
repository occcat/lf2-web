"""Check the completeness of the local five-repeat evidence, without shipping assets.

Cases that start from a pose no key led to say nothing about a match, so they are counted apart.
"""
import argparse
from collections import Counter, defaultdict
import csv
import json
from pathlib import Path

from console import use_utf8_output
from qa_reach import KINDS, REASONS, is_posed, start_of


def read_rows(path):
    with path.open(encoding="utf-8") as stream:
        for line in stream:
            yield json.loads(line)


def required_runs(case):
    extra = case["expected"]["sustained"] or case["expected"]["end"] == "loop"
    return {(held, repeat) for held in ((1, 42) if extra else (1,)) for repeat in range(5)}


def needs_help(case, placement):
    """Whether somebody was put into the air where the case itself does not ask for it."""
    raised = placement["playerY"] < 0 and case["setup"].get("grounded") is not False
    return raised or placement["targetY"] != 0


def summarize(edition, plan, root, writer):
    cases = plan["cases"] + plan["basic_cases"]
    if len({case["case_id"] for case in cases}) != len(cases):
        raise ValueError(f"{edition} 的用例编号重复")
    pending = [required_runs(case) for case in cases]
    initial = defaultdict(Counter)
    flags = defaultdict(Counter)
    damage = Counter()
    errors = {kind: Counter() for kind in KINDS}
    kinds = [start_of(case)["kind"] for case in cases]
    for row in read_rows(root / f"{edition}.jsonl"):
        i = row["index"]
        if not 0 <= i < len(cases):
            raise ValueError(f"{edition} 的序号越界")
        pending[i].remove((row["held"], row["repeat"]))
        initial[i][row["held"]] += 1
        flags[i].update(f for f in row["flags"] if f != "no-damage")
        errors[kinds[i]].update(f for f in row["flags"] if f != "no-damage")
        if row.get("damage", 0) > 0:
            damage[i] += 1
    missing = sum(map(len, pending))
    if missing:
        raise ValueError(f"{edition} 缺少 {missing} 次首轮记录")

    extra = Counter()
    locations = defaultdict(set)
    helped = {}
    probes = Counter()
    for row in read_rows(root / f"{edition}.extra.jsonl"):
        i = row["index"]
        if cases[i]["case_id"] != row["case_id"]:
            raise ValueError(f"{edition} 二次站位使用了不同的用例表")
        probes[kinds[i]] += 1
        extra[i] += int(row["matched"])
        if row["matched"]:
            key = tuple(row.get(k) for k in ("index", "held", "distance", "playerX", "playerY", "targetY", "targetZ"))
            locations[key].add(row["repeat"])
            helped[key] = needs_help(cases[i], row)

    solid = [key for key, repeats in locations.items() if repeats == set(range(5))]
    confirmed = {key[0] for key in solid}
    # Hits on a target that was put into the air, or by an attacker who was, need a second look.
    lifted = confirmed - {key[0] for key in solid if not helped[key]} - set(damage)
    partners = defaultdict(set)
    if edition == "ntsd":
        for row in read_rows(root / "ntsd.partners.jsonl"):
            i = row["index"]
            if cases[i]["case_id"] != row["case_id"]:
                raise ValueError("配套对象测试的用例表不匹配")
            if row["confirmed"]:
                partners[i].add(row["repeat"])
            else:
                errors["keys"]["partner"] += 1
    paired = {i for i, repeats in partners.items() if repeats == set(range(5))}
    checks = defaultdict(Counter)
    check_rows = defaultdict(Counter)
    for row in read_rows(root / f"{edition}.confirm.jsonl"):
        kind = row["check"]
        checks[kind]["runs"] += 1
        if row["observed"]:
            checks[kind]["confirmed"] += 1
        elif kind == "reject":
            errors[start_of(plan["invalid_edges"][row["index"]])["kind"]]["unsafe-input"] += 1
        if kind != "reject":
            check_rows[row["index"]][kind] += int(row["observed"])
            check_rows[row["index"]][kind + "_total"] += 1
    invalid = [edge for edge in plan["invalid_edges"] if not edge.get("repaired")]
    if checks["reject"]["runs"] != len(invalid) * 5:
        raise ValueError(f"{edition} 缺少无效输入验证")
    for i, case in enumerate(cases):
        route = case["route"]
        start = start_of(case)
        result = check_rows[i]
        writer.writerow([edition, i, case["case_id"], case["character_id"],
                         route.get("mechanism", route["kind"]), case["source_frame"],
                         case["target_frame"], KINDS[start["kind"]], REASONS.get(start.get("reason"), ""),
                         "" if start.get("damage") is None else start["damage"], initial[i][1], initial[i][42], damage[i],
                         result["fixed"], result["fixed_total"], result["ally"], result["ally_total"],
                         extra.get(i, ""), len(partners.get(i, ())), " ".join(flags[i])])

    def names(chosen):
        return [cases[i]["case_id"] for i in sorted(chosen)]

    def count(kind):
        mine = {i for i, other in enumerate(kinds) if other == kind}
        return {
            "cases": len(mine), "runs": sum(initial[i].total() for i in mine), "errors": errors[kind],
            "damaged": len(mine & set(damage)), "candidates": len(mine & set(extra)),
            "geometry_runs": probes[kind], "five_hits": len(mine & confirmed), "lifted": names(mine & lifted),
            "partner_hits": len(mine & paired), "unconfirmed": names(mine & set(extra) - confirmed - paired),
            "invalid": sum(start_of(edge)["kind"] == kind for edge in invalid),
        }

    return {
        "characters": len(plan["characters"]),
        "direct": sum(bool(c["direct"]) for c in plan["characters"]),
        "skills": len(plan["cases"]), "basic": len(plan["basic_cases"]), "checks": checks,
        "starts": {kind: count(kind) for kind in KINDS},
        "reasons": Counter(start_of(case)["reason"] for case in cases if is_posed(case)),
        # Matches reached these by keys and saw them work, but not hurt anybody the way the sweep did.
        "only_placed_damage": names(i for i in damage if start_of(cases[i]).get("damage") == 0),
    }


def write_report(plans, results):
    """Write cases.csv and skills.json for the given (edition, plan) pairs and return the statistics."""
    with (results / "cases.csv").open("w", encoding="utf-8-sig", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(["版本", "序号", "用例", "角色编号", "入口", "起始帧", "目标帧", "起手",
                         "未确认的原因", "按键打出的扣血", "轻按次数", "长按次数", "首轮扣血次数", "定点扣血次数", "定点复测次数", "治疗次数",
                         "治疗复测次数", "补测站位扣血次数", "配套对象验证次数", "执行异常"])
        report = {ed: summarize(ed, plan, results, writer) for ed, plan in plans}
    summary = json.dumps(report, ensure_ascii=False, indent=2) + "\n"
    (results / "skills.json").write_text(summary, encoding="utf-8")
    return report


def main():
    use_utf8_output()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("matrix", type=Path)
    parser.add_argument("results", type=Path)
    args = parser.parse_args()
    plans = json.loads(args.matrix.read_text(encoding="utf-8"))
    report = write_report(plans.items(), args.results)
    if any(start["errors"] for row in report.values() for start in row["starts"].values()):
        raise SystemExit("存在执行异常，请检查 skills.json 与 cases.csv")
    print("已核对全部首轮记录，请对照 skills.json 中的补测结果与未确认清单。")


if __name__ == "__main__":
    main()
