//! Markdown report comparing one or more runs of the same plan.

use crate::frames::{Frame, Run};
use crate::plan::Case;
use crate::stats::{rank, Cause, Load, Misses, Summary, BUDGETS_MS};
use std::fmt::Write as _;

/// A measured column and its display name.
type Part = (&'static str, fn(&Frame) -> f32);

const PARTS: [Part; 14] = [
    ("模拟步进（不含音效解码）", |f| {
        Cause::Simulation.cost(f)
    }),
    ("首次渲染", |f| f.render_first),
    ("再次渲染（贴图已缓存）", |f| f.render_again),
    ("其中光栅：背景", |f| f.raster_background),
    ("其中光栅：角色与特效", |f| f.raster_sprites),
    ("其中光栅：血条与文字", |f| f.raster_overlay),
    ("混音（每逻辑帧）", |f| f.mix),
    ("状态 JSON（每次）", |f| f.json),
    ("帧缓冲拷贝", |f| f.copy),
    ("贴图解码（发生时）", |f| {
        nonzero(f.texture_decode())
    }),
    ("音效解码（发生时）", |f| {
        nonzero(Cause::SoundDecode.cost(f))
    }),
    ("最重显示帧", |f| f.heaviest_display_frame()),
    ("每逻辑帧 CPU，60 Hz 屏", |f| f.cpu_per_tick(60.0)),
    ("每逻辑帧 CPU，144 Hz 屏", |f| f.cpu_per_tick(144.0)),
];

/// One "slowest first" table: which cases it covers, how they are grouped and what orders them.
struct Ranking {
    title: &'static str,
    kinds: &'static [&'static str],
    name: fn(&Case) -> String,
    key: fn(&Load) -> f32,
}

const SKILLS: &[&str] = &["skill"];
const STAGES: &[&str] = &["stage", "survival"];
const EVERYTHING: &[&str] = &["skill", "stage", "survival", "brawl"];

const RANKINGS: &[Ranking] = &[
    Ranking {
        title: "角色（沙包招式，按最坏显示帧）",
        kinds: SKILLS,
        name: fighter,
        key: |l| l.worst,
    },
    Ranking {
        title: "角色（沙包招式，按热身后 p95）",
        kinds: SKILLS,
        name: fighter,
        key: |l| l.warm.p95,
    },
    Ranking {
        title: "角色（闯关与生存，按最坏显示帧）",
        kinds: STAGES,
        name: fighter,
        key: |l| l.worst,
    },
    Ranking {
        title: "招式（按最坏显示帧）",
        kinds: SKILLS,
        name: fighter_and_scene,
        key: |l| l.worst,
    },
    Ranking {
        title: "招式（按热身后 p95）",
        kinds: SKILLS,
        name: fighter_and_scene,
        key: |l| l.warm.p95,
    },
    Ranking {
        title: "招式（按模拟步进 p99）",
        kinds: SKILLS,
        name: fighter_and_scene,
        key: |l| l.step_p99,
    },
    Ranking {
        title: "关卡（按热身后 p95）",
        kinds: STAGES,
        name: scene,
        key: |l| l.warm.p95,
    },
    Ranking {
        title: "地图（8 人混战，按热身后 p95）",
        kinds: &["brawl"],
        name: scene,
        key: |l| l.warm.p95,
    },
    Ranking {
        title: "对象数峰值",
        kinds: EVERYTHING,
        name: fighter_and_scene,
        key: |l| l.peak_objects as f32,
    },
];

fn nonzero(value: f32) -> f32 {
    if value > 0.0 {
        value
    } else {
        f32::NAN
    }
}

/// Frames after the opening one, which belongs to the loading screen.
fn in_battle(frames: &[Frame]) -> &[Frame] {
    frames.get(1..).unwrap_or(&[])
}

pub fn render(plan: &[Case], runs: &[Run], top: usize) -> String {
    let mut out = String::from("# 流畅度压测报告\n\n单位为毫秒，另有注明的除外。\n");
    if runs.len() > 1 {
        comparison(&mut out, runs);
    }
    for run in runs {
        let frames = || run.cases.iter().flat_map(|(_, frames)| in_battle(frames));
        let _ = writeln!(out, "\n## {}\n", run.label());
        let rejected = run
            .cases
            .iter()
            .filter(|(log, _)| log.status.starts_with("rejected"))
            .count();
        let _ = writeln!(
            out,
            "{} 个用例，{} 个逻辑帧，{} 个用例未能开局。并行数 {}。\n",
            run.cases.len(),
            frames().count(),
            rejected,
            run.meta["threads"]
        );

        out.push_str(
            "| 阶段 | 次数 | 平均 | p50 | p95 | p99 | 最大 |\n|---|--:|--:|--:|--:|--:|--:|\n",
        );
        for (name, value) in PARTS {
            if let Some(s) = Summary::of(frames().map(value)) {
                summary_row(&mut out, name, s);
            }
        }
        let opening = |value: fn(&Frame) -> f32| {
            Summary::of(run.cases.iter().filter_map(|(_, f)| f.first().map(value)))
        };
        let enter = run.cases.iter().map(|(log, _)| log.enter_us as f32);
        if let Some(s) = Summary::of(enter) {
            summary_row(&mut out, "开局布置", s);
        }
        if let Some(s) = opening(|f| f.render_first) {
            summary_row(&mut out, "开局首帧渲染", s);
        }

        out.push_str("\n| 预算 | 超出的显示帧 | 占比 | 主要成因 |\n|--:|--:|--:|---|\n");
        for budget in BUDGETS_MS {
            let misses = Misses::count(frames(), budget);
            let mut causes: Vec<_> = misses.by_cause.iter().collect();
            causes.sort_by(|a, b| b.1.cmp(a.1));
            let causes: Vec<String> = causes
                .iter()
                .map(|(cause, count)| format!("{} {count}", cause.name()))
                .collect();
            let share = misses.total as f64 * 100.0 / frames().count().max(1) as f64;
            let _ = writeln!(
                out,
                "| {budget} | {} | {share:.3}% | {} |",
                misses.total,
                causes.join("，")
            );
        }

        for table in RANKINGS {
            ranking(&mut out, plan, run, table, top);
        }
        decoded(&mut out, plan, run, top);
    }
    out
}

/// One row per run, so builds of the same plan can be read against each other.
fn comparison(out: &mut String, runs: &[Run]) {
    out.push_str(
        "\n## 各方式对比\n\n| 方式 | 逻辑帧 | 模拟 p99 | 热身后渲染 p50 | 热身后渲染 p95 | 显示帧 p99 | 显示帧最大 | 超 16.7 | 超 6.9 | 60 Hz 每逻辑帧 CPU |\n|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|\n",
    );
    for run in runs {
        let frames = || run.cases.iter().flat_map(|(_, frames)| in_battle(frames));
        let summary = |value: fn(&Frame) -> f32| Summary::of(frames().map(value));
        let (Some(step), Some(render), Some(display), Some(cpu)) = (
            summary(|f| Cause::Simulation.cost(f)),
            summary(|f| f.render_again),
            summary(Frame::heaviest_display_frame),
            summary(|f| f.cpu_per_tick(60.0)),
        ) else {
            continue;
        };
        let over = |budget| Misses::count(frames(), budget).total;
        let _ = writeln!(
            out,
            "| {} | {} | {:.3} | {:.3} | {:.3} | {:.3} | {:.3} | {} | {} | {:.3} |",
            run.label(),
            step.count,
            step.p99 / 1000.0,
            render.p50 / 1000.0,
            render.p95 / 1000.0,
            display.p99 / 1000.0,
            display.max / 1000.0,
            over(BUDGETS_MS[1]),
            over(BUDGETS_MS[2]),
            cpu.mean / 1000.0
        );
    }
}

fn summary_row(out: &mut String, name: &str, s: Summary) {
    let [mean, p50, p95, p99, max] = [s.mean, s.p50, s.p95, s.p99, s.max].map(|us| us / 1000.0);
    let _ = writeln!(
        out,
        "| {name} | {} | {mean:.3} | {p50:.3} | {p95:.3} | {p99:.3} | {max:.3} |",
        s.count
    );
}

fn fighter(case: &Case) -> String {
    format!("{} {}", case.edition.as_str(), case.fighter)
}

fn scene(case: &Case) -> String {
    format!("{} {}", case.edition.as_str(), case.scene)
}

fn fighter_and_scene(case: &Case) -> String {
    format!("{} · {}", fighter(case), case.scene)
}

fn ranking(out: &mut String, plan: &[Case], run: &Run, table: &Ranking, top: usize) {
    let groups = run.cases.iter().filter_map(|(log, frames)| {
        let case = plan.get(log.case)?;
        table
            .kinds
            .contains(&case.kind.as_str())
            .then(|| ((table.name)(case), in_battle(frames)))
    });
    let loads = rank(groups, table.key);
    if loads.is_empty() {
        return;
    }
    let _ = writeln!(
        out,
        "\n### {}\n\n| 名称 | 逻辑帧 | 热身后 p50 | 热身后 p95 | 最坏显示帧 | 超 16.7 | 模拟 p99 | 对象峰值 | 其中冻结 |\n|---|--:|--:|--:|--:|--:|--:|--:|--:|",
        table.title
    );
    for load in loads.iter().take(top) {
        let _ = writeln!(
            out,
            "| {} | {} | {:.3} | {:.3} | {:.3} | {} | {:.3} | {} | {} |",
            load.name.replace('|', "/"),
            load.ticks,
            load.warm.p50 / 1000.0,
            load.warm.p95 / 1000.0,
            load.worst / 1000.0,
            load.over_60hz,
            load.step_p99 / 1000.0,
            load.peak_objects,
            load.peak_stuck
                .map_or("—".to_string(), |stuck| stuck.to_string())
        );
    }
}

/// Files whose first use in the middle of a fight cost the most.
fn decoded(out: &mut String, plan: &[Case], run: &Run, top: usize) {
    let mut worst = std::collections::BTreeMap::<String, (f32, usize)>::new();
    for (log, frames) in &run.cases {
        let Some(case) = plan.get(log.case) else {
            continue;
        };
        for (tick, path) in &log.decoded {
            // A tick that loads several files cannot be split between them.
            let alone = log.decoded.iter().filter(|(t, _)| t == tick).count() == 1;
            let Some(frame) = frames.get(*tick).filter(|_| alone) else {
                continue;
            };
            let cost = frame.texture_decode().max(Cause::SoundDecode.cost(frame));
            let entry = worst
                .entry(format!("{} {path}", case.edition.as_str()))
                .or_default();
            entry.0 = entry.0.max(cost);
            entry.1 += 1;
        }
    }
    if worst.is_empty() {
        return;
    }
    let mut worst: Vec<_> = worst.into_iter().collect();
    worst.sort_by(|a, b| b.1 .0.total_cmp(&a.1 .0));
    out.push_str("\n### 战斗中首次解码的文件\n\n| 文件 | 最大耗时 | 用例数 |\n|---|--:|--:|\n");
    for (path, (cost, cases)) in worst.into_iter().take(top) {
        let _ = writeln!(out, "| {path} | {:.3} | {cases} |", cost / 1000.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::{tests::plain_frame, CaseLog, COLUMNS};
    use crate::plan::Action;
    use lf2_core::Edition;
    use serde_json::json;

    #[test]
    fn report_ignores_the_opening_frame_and_names_the_hitch() {
        let case = |fighter: &str| Case {
            edition: Edition::Ntsd,
            kind: "skill".into(),
            fighter: fighter.into(),
            scene: "ball [Fa->235 right]".into(),
            ticks: 3,
            action: Action::Skill {
                args: Vec::new(),
                held: 1,
            },
        };
        let mut opening = plain_frame();
        opening.render_first = 90_000.0;
        opening.new_textures = 9.0;
        let mut hitch = plain_frame();
        hitch.render_first = 20_000.0;
        hitch.new_textures = 1.0;
        let log = |case, decoded| CaseLog {
            case,
            status: "completed".into(),
            rows: 3,
            decoded,
            ..CaseLog::default()
        };
        let run = |label: &str| Run {
            meta: json!({"label": label, "threads": 1, "columns": COLUMNS}),
            cases: vec![
                (log(0, vec![]), vec![opening, plain_frame(), plain_frame()]),
                (
                    log(1, vec![(2, "sprite/big.bmp".into())]),
                    vec![opening, plain_frame(), hitch],
                ),
            ],
        };

        let text = render(&[case("1 A"), case("2 B")], &[run("native")], 5);
        assert!(text.contains("2 个用例，4 个逻辑帧，0 个用例未能开局"));
        assert!(text.contains("| 16.7 | 1 | 25.000% | 贴图解码 1 |"));
        assert!(text.contains("| 33.3 | 0 | 0.000% |  |"));
        assert!(text.contains("| ntsd sprite/big.bmp | 19.000 | 1 |"));
        let worst_first = text.find("| ntsd 2 B |") < text.find("| ntsd 1 A |");
        assert!(worst_first);
        assert!(!text.contains("各方式对比"));

        let both = render(
            &[case("1 A"), case("2 B")],
            &[run("native"), run("wasm")],
            5,
        );
        assert!(both.contains("| native | 4 | 0.100 |"));
        assert!(both.contains("| wasm | 4 | 0.100 |"));
    }
}
