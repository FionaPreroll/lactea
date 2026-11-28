//! Nesting limits: any program either compiles and runs or is rejected with an error. A stack overflow aborts the
//! process instead, so every shape that recurses in the parser, the ns-eel2 preprocessor or the interpreter is driven
//! past the default depth limit, compiled and run on a small thread stack in both dialects.

use lactea_eel::{Context, DEFAULT_MAX_DEPTH, Dialect, GlobalMemory};
use std::sync::Arc;

/// 1 MiB (an Android background thread) for an optimised build; unoptimised code needs about four times the stack per
/// level, see [`DEFAULT_MAX_DEPTH`].
const STACK: usize = if cfg!(debug_assertions) {
    4 << 20
} else {
    1 << 20
};

fn on_small_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("evaluator thread");
}

fn shapes(n: usize) -> Vec<(&'static str, String)> {
    let r = |s: &str| s.repeat(n);
    vec![
        ("parentheses", format!("x = {}1{};", r("("), r(")"))),
        ("unary", format!("x = {}1;", r("-"))),
        // variables, not constants: constant chains fold into one node
        ("operator chain", format!("x = y{};", r("+y"))),
        ("mixed chain", format!("x = y{};", r("*y+y"))),
        ("power chain", format!("x = y{};", r("^y"))),
        ("functions", format!("x = {}1{};", r("sin("), r(")"))),
        ("assignments", format!("{}1;", r("x = "))),
        ("if", format!("x = {}1{};", r("if(x, "), r(", 0)"))),
        ("loops", format!("{}x = x + 1{};", r("loop(1, "), r(")"))),
        ("sequences", format!("x = {}1{};", r("(x; "), r(")"))),
        ("megabuf", format!("x = {}0{};", r("megabuf("), r(")"))),
        ("comparisons", format!("x = y{};", r(" < y == y"))),
    ]
}

fn compile_and_run(dialect: Dialect, src: &str) -> bool {
    let mut cx = Context::new(Arc::new(GlobalMemory::with_dialect(dialect)));
    match cx.compile(src) {
        Ok(p) => {
            cx.run(&p);
            true
        }
        Err(_) => false,
    }
}

#[test]
fn every_nesting_shape_is_stack_safe() {
    on_small_stack(|| {
        let limit = DEFAULT_MAX_DEPTH as usize;
        for dialect in [Dialect::ProjectMEval, Dialect::NsEel2] {
            for n in [
                1,
                8,
                64,
                limit / 2,
                limit - 2,
                limit,
                limit + 1,
                limit * 2,
                20_000,
            ] {
                for (_, src) in shapes(n) {
                    // the result does not matter here: reaching the next iteration does
                    compile_and_run(dialect, &src);
                }
            }
        }
    });
}

#[test]
fn deep_programs_are_rejected_with_an_error() {
    on_small_stack(|| {
        for dialect in [Dialect::ProjectMEval, Dialect::NsEel2] {
            for (name, src) in shapes(20_000) {
                let mut cx = Context::new(Arc::new(GlobalMemory::with_dialect(dialect)));
                assert!(
                    cx.compile(&src).is_err(),
                    "{dialect:?} {name}: 20000 levels compiled"
                );
            }
        }
    });
}

#[test]
fn realistic_nesting_still_compiles() {
    // the deepest block of projectM's Cream of the Crop collection needs 123 levels (ns-eel2), 44 (projectm-eval)
    for dialect in [Dialect::ProjectMEval, Dialect::NsEel2] {
        for (name, src) in shapes(100) {
            let mut cx = Context::new(Arc::new(GlobalMemory::with_dialect(dialect)));
            assert!(
                cx.compile(&src).is_ok(),
                "{dialect:?} {name}: 100 levels rejected"
            );
        }
    }
}
