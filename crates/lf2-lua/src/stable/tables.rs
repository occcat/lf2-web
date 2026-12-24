//! Replacements for the parts of the base library that expose how tables are laid out in memory.
//! `piccolo` seeds every table's hash function at random, so its own `pairs`, `next` and `#`
//! answer differently in each run.

use std::cmp::Ordering;

use piccolo::{
    meta_ops, Callback, CallbackReturn, Context, Error, Function, IntoValue, MetaMethod, Table,
    Value,
};

/// More results than any script needs, but few enough to be allocated.
const MAX_UNPACKED: i64 = 4096;

/// Numbers first, then strings, then `true` and `false`. The interpreter leaves a loop when it gets
/// to `false`, so that has to be the last. Tables, functions and userdata only differ by their
/// address and have no order that all peers would agree on.
fn compare(a: Value<'_>, b: Value<'_>) -> Ordering {
    let rank = |v: Value<'_>| match v {
        Value::Integer(_) | Value::Number(_) => 0,
        Value::String(_) => 1,
        _ => 2,
    };
    // A number key that equals an integer is stored as one, so ties only come from rounding.
    let mixed = |i: i64, n: f64| (i as f64).partial_cmp(&n).unwrap_or(Ordering::Less);
    match (a, b) {
        (Value::Integer(a), Value::Integer(b)) => a.cmp(&b),
        (Value::Number(a), Value::Number(b)) => a.total_cmp(&b),
        (Value::Integer(a), Value::Number(b)) => mixed(a, b).then(Ordering::Less),
        (Value::Number(a), Value::Integer(b)) => mixed(b, a).reverse().then(Ordering::Greater),
        (Value::String(a), Value::String(b)) => a.as_bytes().cmp(b.as_bytes()),
        (Value::Boolean(a), Value::Boolean(b)) => b.cmp(&a),
        _ => rank(a).cmp(&rank(b)),
    }
}

/// The keys of `table` that hold a value, unordered.
fn live_keys<'gc>(ctx: Context<'gc>, table: Table<'gc>) -> Result<Vec<Value<'gc>>, Error<'gc>> {
    table
        .iter()
        .map(|(key, _)| match key {
            Value::Integer(_) | Value::Number(_) | Value::String(_) | Value::Boolean(_) => Ok(key),
            other => {
                let message = format!(
                    "cannot iterate over a table with a {} as key: peers would see different orders",
                    other.type_name()
                );
                Err(message.into_value(ctx).into())
            }
        })
        .collect()
}

/// The same in the order in which scripts get to see them.
pub fn sorted_keys<'gc>(
    ctx: Context<'gc>,
    table: Table<'gc>,
) -> Result<Vec<Value<'gc>>, Error<'gc>> {
    let mut keys = live_keys(ctx, table)?;
    keys.sort_unstable_by(|&a, &b| compare(a, b));
    Ok(keys)
}

/// `next(table [, key])` in key order.
pub fn next<'gc>(ctx: Context<'gc>) -> Callback<'gc> {
    Callback::from_fn(&ctx, |ctx, mut exec, mut stack| {
        let (table, last): (Table, Value) = stack.consume(ctx)?;
        let keys = live_keys(ctx, table)?;
        exec.fuel().consume(keys.len() as i32);
        let following = keys
            .into_iter()
            .filter(|&key| last.is_nil() || compare(key, last).is_gt())
            .min_by(|&a, &b| compare(a, b));
        match following {
            Some(key) => stack.replace(ctx, (key, table.get_value(key))),
            None => stack.replace(ctx, Value::Nil),
        }
        Ok(CallbackReturn::Return)
    })
}

/// `pairs(table)` in key order. The order is fixed when the loop starts, so the body may change
/// and clear entries.
pub fn pairs<'gc>(ctx: Context<'gc>) -> Callback<'gc> {
    Callback::from_fn(&ctx, |ctx, mut exec, mut stack| {
        let table: Table = stack.consume(ctx)?;
        let keys = sorted_keys(ctx, table)?;
        exec.fuel().consume(keys.len() as i32);

        let count = keys.len() as i64;
        let order = Table::new(&ctx);
        for (i, key) in (1..).zip(keys) {
            order.set(ctx, i, key)?;
        }
        let step = Callback::from_fn_with(&ctx, order, move |&order, ctx, _, mut stack| {
            let (table, last): (Table, Value) = stack.consume(ctx)?;
            let key_at = |i: i64| order.get_value(Value::Integer(i));
            // First position after `last`.
            let (mut low, mut high) = (1, count + 1);
            while !last.is_nil() && low < high {
                let middle = low + (high - low) / 2;
                if compare(key_at(middle), last).is_gt() {
                    high = middle;
                } else {
                    low = middle + 1;
                }
            }
            let entry = (low..=count)
                .map(|i| (key_at(i), table.get_value(key_at(i))))
                .find(|(_, value)| !value.is_nil());
            match entry {
                Some(entry) => stack.replace(ctx, entry),
                None => stack.replace(ctx, Value::Nil),
            }
            Ok(CallbackReturn::Return)
        });
        stack.replace(ctx, (step, table));
        Ok(CallbackReturn::Return)
    })
}

/// Some `n` with `t[n] ~= nil` and `t[n + 1] == nil`. Depends on nothing but the contents.
pub fn border(table: Table<'_>) -> i64 {
    let present = |i: i64| !table.get_value(Value::Integer(i)).is_nil();
    let (mut low, mut high) = (0, 1);
    while present(high) {
        if high > i64::MAX / 2 {
            return high;
        }
        (low, high) = (high, high * 2);
    }
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if present(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

/// What `#value` evaluates to.
pub fn length<'gc>(ctx: Context<'gc>) -> Callback<'gc> {
    Callback::from_fn(&ctx, |ctx, _, mut stack| {
        match stack.get(0) {
            Value::Table(table) if table.metatable().is_none() => {
                stack.replace(ctx, border(table));
            }
            value => match meta_ops::len(ctx, value)? {
                meta_ops::MetaResult::Value(length) => stack.replace(ctx, length),
                meta_ops::MetaResult::Call(call) => {
                    stack.replace(ctx, call.args[0]);
                    return Ok(CallbackReturn::Call {
                        function: call.function,
                        then: None,
                    });
                }
            },
        }
        Ok(CallbackReturn::Return)
    })
}

/// `table.unpack(list [, i [, j]])`
pub fn unpack<'gc>(ctx: Context<'gc>) -> Callback<'gc> {
    Callback::from_fn(&ctx, |ctx, _, mut stack| {
        let (table, first, last): (Table, Option<i64>, Option<i64>) = stack.consume(ctx)?;
        let first = first.unwrap_or(1);
        let last = last.unwrap_or_else(|| border(table));
        if last.saturating_sub(first) >= MAX_UNPACKED {
            return Err("too many results to unpack".into_value(ctx).into());
        }
        stack.extend((first..=last).map(|i| table.get_value(Value::Integer(i))));
        Ok(CallbackReturn::Return)
    })
}

/// `tostring(value)`, without the memory address of tables, functions and userdata.
pub fn tostring<'gc>(ctx: Context<'gc>, original: Function<'gc>) -> Callback<'gc> {
    Callback::from_fn_with(&ctx, original, |&original, ctx, _, mut stack| {
        let value = stack.get(0);
        let metatable = match value {
            Value::Table(t) => t.metatable(),
            Value::UserData(u) => u.metatable(),
            Value::Function(_) | Value::Thread(_) => None,
            _ => {
                return Ok(CallbackReturn::Call {
                    function: original,
                    then: None,
                })
            }
        };
        if metatable.is_some_and(|m| !m.get(ctx, MetaMethod::ToString).is_nil()) {
            return Ok(CallbackReturn::Call {
                function: original,
                then: None,
            });
        }
        stack.replace(ctx, value.type_name());
        Ok(CallbackReturn::Return)
    })
}
