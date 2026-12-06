//! Native Rayon pools return the same ordered values as sequential execution.
#![cfg(feature = "parallel")]

use tenorquant_core::{Error, Result, parallel};

fn on<T: Send>(threads: usize, operation: impl FnOnce() -> T + Send) -> Result<T> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map_err(|error| Error::InvalidInput(error.to_string()))?;
    Ok(pool.install(operation))
}

#[test]
fn map_is_identical_on_one_and_several_threads() -> Result<()> {
    let items: Vec<u64> = (0..1_000).collect();
    let sequential = on(1, || parallel::map(&items, |value| value * 3))?;
    let concurrent = on(4, || parallel::map(&items, |value| value * 3))?;
    assert_eq!(sequential, concurrent);
    Ok(())
}
