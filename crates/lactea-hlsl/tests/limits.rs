//! Nesting limits: any input either translates or is rejected with an error. A stack overflow aborts the process
//! instead, so every shape that recurses somewhere in the translator is driven past `Options::max_depth` on a thread
//! with a 1 MiB stack (an Android background thread), in whatever profile the tests are built with.

use lactea_abi::PassKind;
use lactea_hlsl::{DEFAULT_MAX_DEPTH, Options, TranslateError, translate};

const STACK: usize = 1 << 20;

fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(f)
        .expect("spawn")
        .join()
        .expect("translator thread")
}

fn comp(body: &str) -> Result<lactea_hlsl::Translated, TranslateError> {
    translate(
        PassKind::Comp,
        &format!("shader_body {{ {body} }}"),
        &Options::default(),
    )
}

/// Shapes that nest `n` levels deep, each built from a different recursive rule.
fn shapes(n: usize) -> Vec<(&'static str, String)> {
    let r = |s: &str| s.repeat(n);
    vec![
        ("parentheses", format!("ret = {}0.5{};", r("("), r(")"))),
        ("unary", format!("ret = {}0.5;", r("- "))),
        ("casts", format!("ret = {}0.5;", r("(float)"))),
        ("assignments", format!("float x; ret = {}0.5;", r("x = "))),
        ("operator chain", format!("ret = 0.5{};", r(" + 0.5"))),
        ("swizzle chain", format!("ret = ret{};", r(".x"))),
        (
            "constructors",
            format!("ret = {}0.5{};", r("float("), r(")")),
        ),
        ("calls", format!("ret = {}0.5{};", r("sin("), r(")"))),
        ("blocks", format!("{} ret = 0.5; {}", r("{"), r("}"))),
        ("if chain", format!("{} ret = 0.5;", r("if (ret.x > 0) "))),
        (
            "else-if chain",
            format!(
                "if (ret.x > 0) ret = 0.5; {}",
                r("else if (ret.x > 0) ret = 0.5; ")
            ),
        ),
        ("loops", format!("{} ret = 0.5;", r("while (ret.x > 2) "))),
        (
            "initializers",
            format!("float x[1] = {}0.5{}; ret = x[0];", r("{"), r("}")),
        ),
        (
            "macro arguments",
            format!("\n#define F(a) (a)\nret = {}0.5{};", r("F("), r(")")),
        ),
        (
            "#if",
            format!("\n#if {}1{}\nret = 0.5;\n#endif\n", r("("), r(")")),
        ),
        (
            "#if unary",
            format!("\n#if {}1\nret = 0.5;\n#endif\n", r("!")),
        ),
    ]
}

#[test]
fn every_nesting_shape_is_stack_safe_on_a_1_mib_stack() {
    on_small_stack(|| {
        let limit = DEFAULT_MAX_DEPTH as usize;
        for n in (1..=limit + 8).chain([limit * 2, limit * 8, 20_000]) {
            for (name, body) in shapes(n) {
                // the result does not matter here: reaching the next iteration does
                let _ = comp(&body).map_err(|e| (name, e));
            }
        }
    });
}

#[test]
fn deep_input_is_rejected_with_an_error() {
    on_small_stack(|| {
        for (name, body) in shapes(20_000) {
            match comp(&body) {
                Ok(_) => panic!("{name}: 20000 levels translated"),
                Err(e) => {
                    let msg = e.to_string();
                    assert!(
                        msg.contains("nesting deeper than") || msg.contains("expansion too large"),
                        "{name}: unexpected error {msg}"
                    );
                }
            }
        }
    });
}

#[test]
fn realistic_nesting_still_translates() {
    // well past the 8 levels of the deepest shader in projectM's Cream of the Crop collection
    for (name, body) in shapes(16) {
        if matches!(
            name,
            "if chain" | "loops" | "constructors" | "initializers" | "#if unary"
        ) {
            continue; // exercises the recursion, but is not valid HLSL at this depth (types or constant conditions)
        }
        assert!(
            comp(&body).is_ok(),
            "{name}: 16 levels rejected: {:?}",
            comp(&body).err()
        );
    }
}

#[test]
fn max_depth_is_configurable() {
    // each parenthesis takes two levels of parser recursion (`assign_expr` and `terminal`)
    let body = format!("ret = {}0.5{};", "(".repeat(20), ")".repeat(20));
    let src = format!("shader_body {{ {body} }}");
    let mut strict = Options::default();
    strict.max_depth = 16;
    assert!(translate(PassKind::Comp, &src, &strict).is_err());
    assert!(translate(PassKind::Comp, &src, &Options::default()).is_ok());
}
