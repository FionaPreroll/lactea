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

#[test]
fn loop_budget_bounds_nested_loops() {
    let gm = Arc::new(GlobalMemory::new());
    let mut cx = Context::new(gm.clone());
    let n = cx.var("n");
    // 2^40 iterations unbounded; the budget ends it after 1000 body runs
    let p = cx
        .compile("loop(1048576, loop(1048576, n = n + 1));")
        .unwrap();
    gm.set_loop_budget(Some(1000));
    let t = std::time::Instant::now();
    cx.run(&p);
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
    // the outer loop's runs count too: 1000 iterations in all, the inner body ran 999 times
    assert_eq!(cx.get(n), 999.0);
    assert!(gm.loop_budget_exhausted());

    gm.refill_loop_budget();
    assert!(!gm.loop_budget_exhausted());
    cx.set(n, 0.0);
    let small = cx.compile("loop(10, n = n + 1);").unwrap();
    cx.run(&small);
    assert_eq!(cx.get(n), 10.0);
    assert!(!gm.loop_budget_exhausted());
}

#[test]
fn loop_budget_bounds_while_and_is_shared_by_contexts() {
    for dialect in [Dialect::ProjectMEval, Dialect::NsEel2] {
        let gm = Arc::new(GlobalMemory::with_dialect(dialect));
        gm.set_loop_budget(Some(100));
        let (mut a, mut b) = (Context::new(gm.clone()), Context::new(gm.clone()));
        let (na, nb) = (a.var("n"), b.var("n"));
        let pa = a.compile("while(n = n + 1; 1);").unwrap();
        let pb = b.compile("while(n = n + 1; 1);").unwrap();
        a.run(&pa);
        b.run(&pb);
        // `while` runs its body once before it repeats; the repeats share the 100 iterations
        assert_eq!(a.get(na) + b.get(nb), 102.0, "{dialect:?}");
    }
}

#[test]
fn loops_are_unlimited_by_default() {
    let mut cx = Context::new(Arc::new(GlobalMemory::new()));
    let n = cx.var("n");
    let p = cx.compile("loop(2000, loop(2000, n = n + 1));").unwrap();
    cx.run(&p);
    assert_eq!(cx.get(n), 4_000_000.0);
}

#[test]
fn memory_budget_drops_writes_beyond_it() {
    let gm = Arc::new(GlobalMemory::new());
    gm.set_memory_budget(Some(2 * lactea_eel::MEM_BLOCK_BYTES));
    let (mut a, mut b) = (Context::new(gm.clone()), Context::new(gm.clone()));
    // one block in each context: the budget of two is spent
    let pa = a.compile("megabuf(0) = 1; x = megabuf(0);").unwrap();
    let pb = b
        .compile("megabuf(65536) = 2; x = megabuf(65536);")
        .unwrap();
    a.run(&pa);
    b.run(&pb);
    assert_eq!((a.megabuf(0), b.megabuf(65536)), (1.0, 2.0));
    assert!(!gm.memory_budget_exhausted());
    // a third block (local or global) is refused: the write is dropped, the slot reads 0
    let pc = a
        .compile("megabuf(200000) = 3; gmegabuf(0) = 4; y = megabuf(200000) + gmegabuf(0);")
        .unwrap();
    let y = a.var("y");
    a.run(&pc);
    assert_eq!(a.get(y), 0.0);
    assert!(gm.memory_budget_exhausted());
    // writes into blocks already held still land
    let pd = a.compile("megabuf(5) = 7;").unwrap();
    a.run(&pd);
    assert_eq!(a.megabuf(5), 7.0);
    // freeing a context's memory returns its blocks
    a.free_memory();
    let pe = b.compile("megabuf(300000) = 9;").unwrap();
    b.run(&pe);
    assert_eq!(b.megabuf(300000), 9.0);
}

#[test]
fn memory_budget_bounds_memset() {
    let gm = Arc::new(GlobalMemory::new());
    gm.set_memory_budget(Some(lactea_eel::MEM_BLOCK_BYTES));
    let mut cx = Context::new(gm.clone());
    // all 128 blocks (64 MiB) unbounded; one block with the budget
    let p = cx.compile("memset(0, 1, 8388608);").unwrap();
    cx.run(&p);
    assert_eq!(cx.megabuf(0), 1.0);
    assert_eq!(cx.megabuf(65536), 0.0);
    assert!(gm.memory_budget_exhausted());
}
