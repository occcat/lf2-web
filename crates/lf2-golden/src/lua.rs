//! What scripts can observe of the interpreter. Peers in an online match run the same scripts, so
//! every answer has to be the same in each run and on each platform.

use crate::digest::hash_bytes;
use crate::record::Record;
use lf2_lua::{LuaSandbox, SandboxConfig, SandboxError};

/// A scene and its answers by name. Every answer is a Lua expression that yields a string.
type Scene = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

const SCENES: &[Scene] = &[
    (
        "tables",
        r#"
local function walk(t)
    local out = ""
    for k, v in pairs(t) do out = out .. tostring(k) .. "=" .. tostring(v) .. " " end
    return out
end
local function walk_next(t)
    local out, k, v = "", next(t)
    while k ~= nil do
        out = out .. tostring(k) .. "=" .. tostring(v) .. " "
        k, v = next(t, k)
    end
    return out
end
local names = {}
for i = 1, 40 do names["key" .. i * 7 % 41] = i end
local mixed = { 10, 20, 30, [100] = 1, [-5] = 2, [1.5] = 3, [2^60] = 4, x = 5, y = 6, [true] = 7, [false] = 8 }
local cleared = {}
for i = 1, 30 do cleared["n" .. i] = i end
for k, v in pairs(cleared) do if v % 3 == 0 then cleared[k] = nil else cleared[k] = -v end end
"#,
        &[
            ("names", "walk(names)"),
            ("mixed", "walk(mixed)"),
            ("next", "walk_next(names) .. walk_next(mixed)"),
            ("cleared", "walk(cleared)"),
        ],
    ),
    (
        "text",
        "local function no() end",
        &[
            ("table", "tostring({})"),
            ("function", "tostring(no) .. tostring(tostring)"),
            ("numbers", "tostring(0.1 + 0.2) .. 1e300 * 1e10 .. -(0 / 0) .. 0 / 0 .. 1e15 .. 1e16 .. 3.0 .. -0.0"),
            ("errors", "tostring(select(2, pcall(function() return {} .. 1 end))) .. tostring(select(2, pcall(function() return 1 < {} end)))"),
        ],
    ),
    (
        "math",
        r#"
-- Calls f(x, s, size) with x from 0 to 1, s from 0 to 7 and sizes up to 7 * 7 * 7 ...
local function sample(f)
    local out, seed = "", 1
    for i = 1, 160 do
        seed = (seed * 1103515245 + 12345) % 2147483648
        local size = 1
        for _ = 1, i % 8 do size = size * 7 end
        out = out .. tostring(f(seed / 2147483648, i % 8, size)) .. " "
    end
    return out
end
"#,
        &[
            ("sin", "sample(function(x, s, size) return math.sin((x - 0.5) * 10 * size) end)"),
            ("cos", "sample(function(x, s, size) return math.cos((x - 0.5) * 10 * size) end)"),
            ("tan", "sample(function(x, s, size) return math.tan((x - 0.5) * 10 * size) end)"),
            ("asin", "sample(function(x) return math.asin(x * 2 - 1) end)"),
            ("acos", "sample(function(x) return math.acos(x * 2 - 1) end)"),
            ("atan", "sample(function(x, s, size) return math.atan((x - 0.5) * size) end)"),
            ("atan2", "sample(function(x, s) return math.atan(x - 0.5, 3.5 - s) end)"),
            ("exp", "sample(function(x, s) return math.exp((x - 0.5) * 30 * s) end)"),
            ("log", "sample(function(x, s, size) return math.log(x * size) end)"),
            ("log-base", "sample(function(x, s, size) return math.log(x * size, s + 2) end)"),
            ("power", "sample(function(x, s) return (x * 20) ^ (s - 3.3) end)"),
            ("square", "sample(function(x) return (x * 20) ^ 2 end)"),
            ("sqrt", "sample(function(x, s, size) return math.sqrt(x * size) end)"),
            ("rest", "sample(function(x) return math.fmod(x * 9 - 5, 1.7) .. math.floor(x * 99) .. math.ceil(-x * 99) .. math.deg(x) .. math.rad(x) .. (x * 9 - 5) % 1.7 .. (x * 9 - 5) // 1.7 end)"),
        ],
    ),
];

/// The answers of every scene, readable. Hashing them loses what differs.
pub fn answers() -> Vec<(&'static str, Vec<(&'static str, String)>)> {
    let ask = |setup: &str, expression: &str| {
        let mut sandbox = LuaSandbox::new(SandboxConfig {
            max_load_fuel: 2_000_000,
            max_memory_bytes: 16 << 20,
            ..SandboxConfig::default()
        });
        let script =
            format!("{setup}\nlf2.register_item({{ id = 'answer', name = {expression} }})");
        match sandbox.load_script("probe.lua", &script) {
            Ok(_) => {
                let answer = sandbox.registry().get_entity("answer");
                answer.map(|def| def.name.clone()).unwrap_or_default()
            }
            Err(error) => error.to_string(),
        }
    };
    SCENES
        .iter()
        .map(|(scene, setup, questions)| {
            let answers = questions.iter().map(|&(name, q)| (name, ask(setup, q)));
            (*scene, answers.collect())
        })
        .collect()
}

/// The smallest budget with which a script that uses a bit of everything finishes.
fn fuel_needed() -> u64 {
    let script = r#"
local t = {}
for i = 1, 200 do t["k" .. i] = { i, i * 0.5 } end
local sum = 0
for k, v in pairs(t) do sum = sum + #v + v[2] ^ 2 + math.sin(v[1]) end
lf2.register_item({ id = "sum", name = tostring(sum) })
"#;
    let (mut too_little, mut enough) = (0, 1 << 20);
    while enough - too_little > 1 {
        let limit = (enough + too_little) / 2;
        let mut sandbox = LuaSandbox::new(SandboxConfig {
            max_load_fuel: limit,
            ..SandboxConfig::default()
        });
        match sandbox.load_script("fuel.lua", script) {
            Ok(_) => enough = limit,
            Err(SandboxError::FuelExhausted { .. }) => too_little = limit,
            Err(error) => panic!("{error}"),
        }
    }
    enough as u64
}

pub fn record_all() -> Vec<Record> {
    let mut records: Vec<_> = answers()
        .into_iter()
        .map(|(scene, answers)| Record {
            scene: format!("lua/{scene}"),
            frame: 0,
            values: answers
                .iter()
                .map(|(name, answer)| (*name, hash_bytes(answer.as_bytes())))
                .collect(),
        })
        .collect();
    records.push(Record {
        scene: "lua/fuel".into(),
        frame: 0,
        values: vec![("needed", fuel_needed())],
    });
    records
}
