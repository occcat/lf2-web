//! The readable half of the result: totals, then every place that needs a look.

use crate::finding::{Cause, Finding, Severity};
use lf2_core::Edition;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// What each kind of finding means, for people. The order is that of the report.
pub const ISSUES: &[(&str, &str)] = &[
    ("missing-ui", "引擎直接引用的界面图缺失"),
    ("ui-too-small", "界面图比引擎裁剪的区域小"),
    ("missing-dat", "清单里的物件文件缺失"),
    ("duplicate-id", "物件编号重复"),
    ("missing-sheet", "贴图文件缺失"),
    ("wrong-cell", "移植版取到的图格与原版不同"),
    ("sheet-numbering", "贴图的起始编号与原版不同"),
    ("shifted-wrong-cell", "换色偏移后取到的图格与原版不同"),
    ("shifted-not-recoloured", "应当换色却画了原色"),
    ("shifted-only-in-port", "换色偏移后原版不画，移植版画了原色"),
    (
        "shifted-wrong-in-original",
        "换色偏移后原版画错，移植版画了原色",
    ),
    ("read-differently", "帧的数值与原版读到的不同"),
    ("strength-read-differently", "武器强度与原版读到的不同"),
    ("strength-empty", "武器强度表全是 0"),
    ("frame-not-read", "原版有这一帧，移植版没有"),
    ("frame-only-in-port", "移植版有这一帧，原版没有"),
    ("frame-out-of-range", "帧号超出 0 至 399"),
    ("too-many-sheets", "贴图数量超出原版上限"),
    ("cell-partly-outside", "图格有一部分在贴图之外"),
    ("cell-outside-bitmap", "图格完全在贴图之外"),
    ("empty-cell", "图格全透明"),
    ("pic-unmapped", "图号不在任何贴图的范围内"),
    ("undefined-spawn-frame", "生成的物件从未定义的帧开始"),
    ("unknown-object", "生成的物件不存在"),
    ("undefined-frame", "跳转到未定义的帧"),
    ("undefined-victim-frame", "被抓者没有指定的帧"),
    ("undefined-weapon-frame", "手持武器没有指定的帧"),
    ("centre-outside-cell", "中心点在图格之外"),
    ("centre-unlike-others", "同一张图在这一帧的中心点与别处不同"),
    ("leap-for-one-frame", "画面偏移一帧后又回到原处"),
    ("feet-off-the-ground", "站在地面的帧，脚不在地面上"),
    ("held-weapon-loose", "手持武器离身体很远"),
    ("blood-loose", "流血点离身体很远"),
    ("no-portrait", "没有声明头像"),
    ("missing-portrait", "头像文件缺失"),
    ("portrait-size", "头像尺寸不标准"),
    ("sheet-too-small", "贴图比声明的格数小"),
    ("frame-defined-twice", "同一帧定义了多次"),
    ("unknown-word", "不认识的字段"),
    ("word-without-number", "字段后面不是数字"),
    ("missing-bg-dat", "清单里的背景文件缺失"),
    ("duplicate-bg-id", "背景编号重复"),
    ("missing-layer", "背景图层的图片缺失"),
    ("missing-shadow", "背景的影子图片缺失"),
    ("shadow-size", "影子图片与声明的尺寸不同"),
    ("too-many-layers", "图层数量超出原版上限"),
    ("layer-path-too-long", "图层路径超出原版的长度上限"),
    ("layer-never-shown", "图层的动画区间永远不成立"),
    ("empty-fill", "色块没有面积"),
    ("layer-off-screen", "图层始终在画面之外"),
    (
        "loop-divides-by-zero",
        "循环图层在 794 宽的背景里会让原版除以零",
    ),
    ("painted-differently", "背景与按原版画法合成的结果不同"),
    ("background-hole", "背景有没盖住的地方"),
    ("background-bar", "背景有整行没盖住，露出黑条"),
    ("colour-key-conflict", "同一张图既要去黑底又要不去"),
    ("stage-without-background", "关卡没有对应的背景"),
    ("bound-past-background", "关卡边界超出背景宽度"),
    ("unknown-stage-object", "关卡引用的物件不存在"),
    ("undefined-stage-frame", "关卡敌人从未定义的帧开始"),
    ("missing-music", "关卡音乐缺失"),
    ("missing-sound", "音效文件缺失"),
    ("sound-over-limit", "音效数量超出原版上限"),
];

/// Everything that was looked at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub objects: usize,
    pub frames: usize,
    /// Frames with a picture.
    pub pictures: usize,
    pub sheets: usize,
    pub backgrounds: usize,
    pub layers: usize,
    pub stages: usize,
    pub sounds: usize,
    pub ui: usize,
}

impl Totals {
    fn columns(&self) -> [usize; 9] {
        [
            self.objects,
            self.frames,
            self.pictures,
            self.sheets,
            self.backgrounds,
            self.layers,
            self.stages,
            self.sounds,
            self.ui,
        ]
    }
}

pub type Results = BTreeMap<Edition, (Totals, Vec<Finding>)>;

fn cause_title(cause: Cause) -> &'static str {
    match cause {
        Cause::Port => "移植版读错或画错",
        Cause::Unsure => "说不准",
        Cause::Data => "数据本身如此，原版也会这样",
    }
}

fn severity_title(severity: Severity) -> &'static str {
    match severity {
        Severity::High => "高",
        Severity::Medium => "中",
        Severity::Low => "低",
    }
}

/// `3, 5-9, 12`
fn ranges(numbers: &BTreeSet<u64>) -> String {
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for &n in numbers {
        match runs.last_mut() {
            Some((_, end)) if *end + 1 == n => *end = n,
            _ => runs.push((n, n)),
        }
    }
    let runs = runs.iter().map(|(start, end)| match end - start {
        0 => format!("{start}"),
        1 => format!("{start}, {end}"),
        _ => format!("{start}-{end}"),
    });
    runs.collect::<Vec<_>>().join(", ")
}

/// The object, background or file a finding belongs to.
fn place(finding: &Finding) -> String {
    let detail = &finding.detail;
    let text = |key: &str| detail.get(key).and_then(Value::as_str).unwrap_or_default();
    for (key, what) in [("object", ""), ("background", "背景 "), ("stage", "关卡 ")] {
        if let (Some(id), false) = (detail.get(key), key == "object" && text("file").is_empty()) {
            let file = text("file");
            let rest = if file.is_empty() { text("name") } else { file };
            return format!("{what}{id} {rest}").trim_end().to_string();
        }
    }
    text("path").to_string()
}

fn frames(finding: &Finding) -> impl Iterator<Item = u64> + '_ {
    let single = finding.detail.get("frame").and_then(Value::as_u64);
    let several = finding.detail.get("frames").and_then(Value::as_array);
    let several = several.into_iter().flatten().filter_map(Value::as_u64);
    single.into_iter().chain(several)
}

pub fn write(results: &Results) -> String {
    let mut out =
        String::from("# 资源引用审计\n\n由 `asset_audit` 生成，含义见 `docs/asset-audit.md`。\n");
    totals(results, &mut out);
    counts(results, &mut out);
    for cause in [Cause::Port, Cause::Unsure, Cause::Data] {
        places(results, cause, &mut out);
    }
    out
}

fn totals(results: &Results, out: &mut String) {
    out.push_str("\n## 检查范围\n\n");
    out.push_str("| 版本 | 物件 | 帧 | 有图的帧 | 贴图 | 背景 | 图层 | 关卡 | 音效 | 界面图 |\n");
    out.push_str("| --- | --: | --: | --: | --: | --: | --: | --: | --: | --: |\n");
    for (edition, (totals, _)) in results {
        write!(out, "| {} |", edition.as_str()).unwrap();
        for n in totals.columns() {
            write!(out, " {n} |").unwrap();
        }
        out.push('\n');
    }
}

fn counts(results: &Results, out: &mut String) {
    out.push_str("\n## 数量\n\n高、中、低三档之和，括号里是其中的高。\n\n| 问题 | 归因 |");
    results
        .keys()
        .for_each(|e| write!(out, " {} |", e.as_str()).unwrap());
    out.push_str("\n| --- | --- |");
    results.keys().for_each(|_| out.push_str(" --: |"));
    out.push('\n');
    for (issue, title) in ISSUES {
        let all = results.values().flat_map(|(_, findings)| findings);
        let Some(cause) = all.filter(|f| f.issue == *issue).map(|f| f.cause).next() else {
            continue;
        };
        write!(out, "| {title} `{issue}` | {} |", cause_title(cause)).unwrap();
        for (_, findings) in results.values() {
            let same = || findings.iter().filter(|f| f.issue == *issue);
            let high = same().filter(|f| f.severity == Severity::High).count();
            match (same().count(), high) {
                (n, 0) => write!(out, " {n} |").unwrap(),
                (n, high) => write!(out, " {n} ({high}) |").unwrap(),
            }
        }
        out.push('\n');
    }
}

/// One line per kind of finding and object, the worst first. What is of little interest or
/// known already is only counted above.
fn places(results: &Results, cause: Cause, out: &mut String) {
    type Line = (Severity, usize, String);
    let mut lines: BTreeMap<(Line, String), BTreeSet<&str>> = BTreeMap::new();
    for (edition, (_, findings)) in results {
        for (order, (issue, _)) in ISSUES.iter().enumerate() {
            let mut by_place: BTreeMap<String, (Severity, usize, BTreeSet<u64>)> = BTreeMap::new();
            let wanted = |f: &&Finding| {
                f.issue == *issue
                    && f.cause == cause
                    && f.known.is_none()
                    && f.severity != Severity::Low
            };
            for finding in findings.iter().filter(wanted) {
                let entry = by_place.entry(place(finding));
                let entry = entry.or_insert((finding.severity, 0, BTreeSet::new()));
                entry.0 = entry.0.min(finding.severity);
                entry.1 += 1;
                entry.2.extend(frames(finding));
            }
            for (place, (severity, count, frames)) in by_place {
                let what = if frames.is_empty() {
                    format!("{count} 处")
                } else {
                    format!("{} 帧：{}", frames.len(), ranges(&frames))
                };
                let editions = lines.entry(((severity, order, place), what)).or_default();
                editions.insert(edition.as_str());
            }
        }
    }
    if lines.is_empty() {
        return;
    }
    write!(out, "\n## {}\n", cause_title(cause)).unwrap();
    let mut last = None;
    for (((severity, order, place), what), editions) in lines {
        if last.replace((severity, order)) != Some((severity, order)) {
            let (issue, title) = ISSUES[order];
            let severity = severity_title(severity);
            write!(out, "\n### {title}（{severity}）`{issue}`\n\n").unwrap();
        }
        let editions: Vec<&str> = editions.into_iter().collect();
        writeln!(out, "- {} `{place}`：{what}", editions.join("、")).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn results(findings: Vec<Finding>) -> Results {
        let totals = Totals {
            objects: 3,
            ..Totals::default()
        };
        [(Edition::Vanilla, (totals, findings))].into()
    }

    #[test]
    fn frames_of_one_object_share_a_line() {
        let at = |frame: u32| {
            let detail = json!({"object": 7, "file": "data/a.dat", "frame": frame});
            Finding::new("wrong-cell", Cause::Port, Severity::High, detail)
        };
        let text = write(&results([3, 4, 5, 9].map(at).to_vec()));
        assert!(
            text.contains("- vanilla `7 data/a.dat`：4 帧：3-5, 9\n"),
            "{text}"
        );
        assert!(
            text.contains("`wrong-cell` | 移植版读错或画错 | 4 (4) |"),
            "{text}"
        );
        assert!(text.contains("| vanilla | 3 |"), "{text}");
    }

    #[test]
    fn known_and_low_findings_are_only_counted() {
        let detail = || json!({"object": 7, "file": "data/a.dat", "frame": 1});
        let known = Finding::new("pic-unmapped", Cause::Data, Severity::High, detail());
        let low = Finding::new("empty-cell", Cause::Data, Severity::Low, detail());
        let text = write(&results(vec![known.known("C6"), low]));
        assert!(!text.contains("data/a.dat"), "{text}");
        assert!(
            text.contains("`empty-cell` | 数据本身如此，原版也会这样 | 1 |"),
            "{text}"
        );
    }
}
