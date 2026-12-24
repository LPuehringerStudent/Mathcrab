//! Ending evaluations from another thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use mathcrab_core::{Environment, ValueError};
use mathcrab_parser::parse_statement;

#[test]
fn a_flag_ends_long_loops() {
    // Compiled loops, a loop in a function, and one left to the interpreter.
    for source in [
        "sum(sum(sin(i*j), j, 1, 1000000), i, 1, 1000000)",
        "sum(f(i), i, 1, 1000000)",
        "sum(sum(re(i + j*1i), j, 1, 1000000), i, 1, 1000000)",
    ] {
        let mut env = Environment::new();
        env.exec(&parse_statement("f(n) := sum(k/n, k, 1, 1000000)").unwrap())
            .unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        env.set_stop_flag(Some(Arc::clone(&flag)));
        let statement = parse_statement(source).unwrap();
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                flag.store(true, Ordering::Relaxed);
            });
            env.exec(&statement)
        });
        assert!(
            matches!(result, Err(ValueError::Stopped)),
            "{source}: {result:?}"
        );
    }
}
