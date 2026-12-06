//! Ordered independent work with identical sequential and native parallel results.

/// Applies `operation` to each item and returns results in input order.
pub fn map<T, R, F>(items: &[T], operation: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync + Send,
{
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        items.par_iter().map(operation).collect()
    }
    #[cfg(not(feature = "parallel"))]
    {
        items.iter().map(operation).collect()
    }
}

/// Applies a fallible operation and returns the first error in input order, or every result.
pub fn try_map<T, R, E, F>(items: &[T], operation: F) -> std::result::Result<Vec<R>, E>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> std::result::Result<R, E> + Sync + Send,
    E: Send,
{
    map(items, operation).into_iter().collect()
}

/// Whether the current native Rayon pool has more than one thread.
pub fn is_parallel() -> bool {
    #[cfg(feature = "parallel")]
    {
        rayon::current_num_threads() > 1
    }
    #[cfg(not(feature = "parallel"))]
    {
        false
    }
}
