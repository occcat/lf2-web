//! Makes scripts give the same answers on every peer of an online match.
//!
//! `piccolo` orders tables by a random seed, prints memory addresses and leaves transcendental
//! functions to the system's math library. The replacements here depend on nothing but their
//! arguments.

mod math;
mod operators;
mod tables;

pub use tables::{border, sorted_keys};

use piccolo::compiler::{compile_chunk, parse_chunk, StringInterner};
use piccolo::{
    Callback, CallbackReturn, Closure, Context, FromMultiValue, FunctionPrototype, IntoValue,
    PrototypeError, String, Table, Value,
};

#[derive(Copy, Clone)]
struct Interner<'gc>(Context<'gc>);

impl<'gc> StringInterner for Interner<'gc> {
    type String = String<'gc>;

    fn intern(&mut self, s: &[u8]) -> Self::String {
        self.0.intern(s)
    }
}

/// Compiles a script whose globals live in `env`, which must have been through [`install`].
pub fn compile<'gc>(
    ctx: Context<'gc>,
    name: &str,
    source: &[u8],
    env: Table<'gc>,
) -> Result<Closure<'gc>, PrototypeError> {
    let mut chunk = parse_chunk(source, Interner(ctx))?;
    operators::replace_operators(&mut chunk, |name| ctx.intern(name.as_bytes()));
    let compiled = compile_chunk(&chunk, Interner(ctx))?;
    let prototype = FunctionPrototype::from_compiled(&ctx, ctx.intern(name.as_bytes()), &compiled);
    Ok(Closure::new(&ctx, prototype, Some(env)).expect("a chunk only needs its environment"))
}

type Elementary = fn(f64) -> f64;

/// A function of numbers.
fn numeric<'gc, A: FromMultiValue<'gc>>(
    ctx: Context<'gc>,
    f: impl Fn(A) -> f64 + 'static,
) -> Callback<'gc> {
    Callback::from_fn(&ctx, move |ctx, _, mut stack| {
        let arguments = stack.consume(ctx)?;
        stack.replace(ctx, f(arguments));
        Ok(CallbackReturn::Return)
    })
}

fn power<'gc>(ctx: Context<'gc>) -> Callback<'gc> {
    Callback::from_fn(&ctx, |ctx, _, mut stack| {
        let (base, exponent) = (stack.get(0), stack.get(1));
        let (Some(x), Some(y)) = (base.to_number(), exponent.to_number()) else {
            let message = format!(
                "attempt to perform arithmetic ({} ^ {})",
                base.type_name(),
                exponent.type_name()
            );
            return Err(message.into_value(ctx).into());
        };
        stack.replace(ctx, math::pow(x, y));
        Ok(CallbackReturn::Return)
    })
}

/// Replaces everything in the globals `env` and the libraries `math` and `table` whose answers
/// could differ between peers.
pub fn install<'gc>(ctx: Context<'gc>, env: Table<'gc>, math: Table<'gc>, table: Table<'gc>) {
    let set = |target: Table<'gc>, name: &'static str, function: Callback<'gc>| {
        target
            .set(ctx, name, function)
            .expect("a string is a valid key");
    };
    set(env, operators::POWER, power(ctx));
    set(env, operators::LENGTH, tables::length(ctx));
    set(env, "next", tables::next(ctx));
    set(env, "pairs", tables::pairs(ctx));
    if let Value::Function(original) = ctx.get_global("tostring") {
        set(env, "tostring", tables::tostring(ctx, original));
    }
    set(table, "unpack", tables::unpack(ctx));

    let functions: [(&'static str, Elementary); 6] = [
        ("sin", math::sin),
        ("cos", math::cos),
        ("tan", math::tan),
        ("asin", math::asin),
        ("acos", math::acos),
        ("exp", math::exp),
    ];
    for (name, f) in functions {
        set(math, name, numeric(ctx, f));
    }
    let atan = |(y, x): (f64, Option<f64>)| match x {
        Some(x) => math::atan2(y, x),
        None => math::atan(y),
    };
    set(math, "atan", numeric(ctx, atan));
    let log = |(x, base): (f64, Option<f64>)| match base {
        Some(base) => math::ln(x) / math::ln(base),
        None => math::ln(x),
    };
    set(math, "log", numeric(ctx, log));
}
