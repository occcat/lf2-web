//! Every peer of an online match runs the scripts itself, so they have to give the same answers in
//! each run. A new sandbox per answer stands for another peer: `piccolo` seeds its tables anew.

use std::collections::BTreeSet;

use lf2_lua::{LuaSandbox, SandboxConfig};

/// What `tostring(expression)` gives after `setup`, or the error.
fn answer(setup: &str, expression: &str) -> String {
    let script =
        format!("{setup}\nlf2.register_item({{ id = 'answer', name = tostring({expression}) }})");
    let mut sandbox = LuaSandbox::new(SandboxConfig::default());
    match sandbox.load_script("answer.lua", &script) {
        Ok(_) => sandbox
            .registry()
            .get_entity("answer")
            .unwrap()
            .name
            .clone(),
        Err(error) => error.to_string(),
    }
}

/// The one answer that 40 peers agree on.
fn agreed(setup: &str, expression: &str) -> String {
    let answers: BTreeSet<_> = (0..40).map(|_| answer(setup, expression)).collect();
    assert_eq!(answers.len(), 1, "{expression} differs: {answers:?}");
    answers.into_iter().next().unwrap()
}

const KEYS: &str = r#"
local t = { z = 1, a = 1, m = 1, ["10"] = 1, [10] = 1, [2] = 1, [2.5] = 1, [-1] = 1, [true] = 1,
    [false] = 1, [""] = 1 }
local looped, stepped = "", ""
local function add(out, k) return out .. type(k) .. ":" .. tostring(k) .. " " end
for k in pairs(t) do looped = add(looped, k) end
local k = next(t)
while k ~= nil do
    stepped = add(stepped, k)
    k = next(t, k)
end
"#;
const ORDER: &str = "number:-1 number:2 number:2.5 number:10 string: string:10 string:a string:m \
                     string:z boolean:true ";

#[test]
fn tables_are_walked_in_key_order() {
    // The interpreter takes the key `false` for the end of a loop.
    assert_eq!(agreed(KEYS, "looped"), ORDER);
    assert_eq!(agreed(KEYS, "stepped"), format!("{ORDER}boolean:false "));
    assert_eq!(agreed("", "next({})"), "nil");
}

#[test]
fn a_loop_may_change_and_clear_entries() {
    let clear = r#"
local t, seen = {}, ""
for i = 1, 30 do t["k" .. i] = i end
for k, v in pairs(t) do
    seen = seen .. k
    t[k] = nil
    t["k" .. (v + 1)] = nil
end
"#;
    // In the order of the names: k1 clears k2, k10 clears k11 and so on.
    assert_eq!(
        agreed(clear, "seen .. ' ' .. tostring(next(t))"),
        "k1k10k12k14k16k18k20k22k24k26k28k3k30k5k7k9 nil"
    );
}

#[test]
fn keys_without_an_order_are_refused() {
    for walk in ["for _ in pairs(t) do end", "next(t)"] {
        let error = agreed(&format!("local t = {{ [{{}}] = 1 }}\n{walk}"), "1");
        assert!(error.contains("table as key"), "{error}");
    }
}

#[test]
fn addresses_stay_hidden() {
    assert_eq!(agreed("", "{}"), "table");
    assert_eq!(agreed("", "tostring"), "function");
    assert_eq!(
        agreed("", "tostring(1.5) .. tostring(nil) .. tostring('x')"),
        "1.5nilx"
    );
}

/// The interpreter keeps some entries in an array and others in a hash table, which depends on the
/// order in which they came.
#[test]
fn lengths_of_tables_with_holes_only_depend_on_their_contents() {
    let build = r#"
local function build(first, last, step)
    local t = {}
    for i = first, last, step do
        if i % 7 ~= 3 then t[i] = i end
    end
    return t
end
local up, down = build(1, 40, 1), build(40, 1, -1)
"#;
    assert_eq!(agreed(build, "#up .. ' ' .. #down"), "40 40");
    let results = "select('#', table.unpack(up)) .. ' ' .. select('#', table.unpack(down))";
    assert_eq!(agreed(build, results), "40 40");
    assert_eq!(agreed("local t = { 1, 2, 3 }", "#t"), "3");
    assert_eq!(agreed("", "#{} .. #'four'"), "04");
}

#[test]
fn rewritten_operators_keep_their_meaning() {
    let cases = [
        ("2 ^ 3 ^ 2", "512"),
        ("-2 ^ 2", "-4"),
        ("2 ^ -1", "0.5"),
        ("3 * 2 ^ 2 * 5", "60"),
        ("'2' ^ 2", "4"),
        ("2 ^ 0.5 == math.sqrt(2)", "true"),
        ("#t + 1", "4"),
        ("-#t", "-3"),
        ("(#t) ^ 2", "9"),
        ("2 ^ #t", "8"),
        ("#t == 3 and not (#t > 3)", "true"),
        ("({ #t, [#t] = 2 ^ 2, n = { (#t) ^ 2 } }).n[1]", "9"),
        ("t[#t] .. t[2 ^ 1 // 1]", "cb"),
        (
            "(function(...) return select('#', ...) ^ 2 end)(1, 2, 3)",
            "9",
        ),
        ("({ f = function(self, n) return n + 1 end }):f(#t)", "4"),
        ("string.rep('y', 2 ^ 1)", "yy"),
    ];
    for (expression, expected) in cases {
        let given = answer("local t = { 'a', 'b', 'c' }", expression);
        let number = |text: &str| text.parse::<f64>().ok();
        assert!(
            given == expected || number(&given).is_some() && number(&given) == number(expected),
            "{expression} is {given}, not {expected}"
        );
    }
}

#[test]
fn operators_are_rewritten_in_every_statement() {
    let script = r#"
local t, sum = { 1, 2 }, 0
local function add(x) sum = sum + x ^ 2 end
function t_length() return #t end
"#;
    // Globals cannot be assigned; the definition above has to fail for that reason alone.
    assert!(answer(script, "1").contains("ROLLBACK_SAFETY_VIOLATION"));

    let script = r#"
local t, sum = { 1, 2, nested = {} }, 0
local function add(x) sum = sum + x ^ 2 end
function t.nested.length() return #t end
t[#t + 1] = 2 ^ 2
t.nested[#t] = #t
if #t ~= 3 then error("if") elseif 2 ^ 2 ~= 4 then error("elseif") else add(#t) end
while #t > 2 do t[#t] = nil end
repeat local n = #t; t[n + 1] = n ^ 2 until n ^ 2 > 8
for i = #t, 2 ^ 0, -(#t // #t) do add(i) end
for _, v in ipairs({ #t, 2 ^ 1 }) do add(v) end
do local pow = #t add(pow) end
goto done
add(100 ^ 2)
::done::
(function() add(#t) end)()
add(t.nested.length())
"#;
    // 9, then 1 + 4 + 9 + 16, 16 + 4 and three times 16 for the four entries of `t`.
    assert_eq!(answer(script, "sum == 107 and #t == 4"), "true");
}

#[test]
fn operators_on_the_wrong_types_are_errors() {
    for (expression, expected) in [
        ("nil ^ 2", "nil ^ number"),
        ("#nil", "nil"),
        ("#{} ^ 2", "table ^ number"),
    ] {
        let error = agreed("", expression);
        assert!(error.contains(expected), "{expression}: {error}");
        let caught = agreed("", &format!("pcall(function() return {expression} end)"));
        assert_eq!(caught, "false", "{expression}");
    }
}

#[test]
fn of_two_frames_with_the_same_id_the_same_one_wins() {
    let winners: BTreeSet<_> = (0..40)
        .map(|_| {
            let mut sandbox = LuaSandbox::new(SandboxConfig::default());
            let script = r#"
lf2.register_character({ id = "twin", frames = {
    a = { id = 7, wait = 1 }, b = { id = 7, wait = 2 }, c = { id = 7, wait = 3 },
} })"#;
            sandbox.load_script("twin.lua", script).unwrap();
            sandbox.registry().get_entity("twin").unwrap().frames[&7].wait
        })
        .collect();
    assert_eq!(winners.into_iter().collect::<Vec<_>>(), [3]);
}

/// Every round keeps less than 250 kB and leaves as much garbage. Whether that has been collected
/// by the time the limit is checked depends on everything that ran before.
#[test]
fn the_memory_limit_only_counts_what_is_in_use() {
    let rounds = "for _ = 1, 4 do local t = {} for i = 1, 1000 do t[i] = { i } end end";
    let refused: Vec<_> = (260_000..400_000)
        .step_by(10_000)
        .filter(|&limit| {
            let mut sandbox = LuaSandbox::new(SandboxConfig {
                max_memory_bytes: limit,
                ..SandboxConfig::default()
            });
            sandbox.load_script("rounds.lua", rounds).is_err()
        })
        .collect();
    assert!(refused.is_empty(), "does not fit into {refused:?}");
}
