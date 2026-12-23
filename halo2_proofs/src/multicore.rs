//! An interface for dealing with the kinds of parallel computations involved in
//! `halo2`. It's currently just a (very!) thin wrapper around `rayon` but may
//! be extended in the future to allow for various parallelism strategies.

#[cfg(all(
    feature = "multicore",
    target_arch = "wasm32",
    not(target_feature = "atomics")
))]
compile_error!(
    "The multicore feature flag is not supported on wasm32 architectures without atomics"
);

#[cfg(feature = "multicore")]
pub use maybe_rayon::{
    current_num_threads,
    iter::{IndexedParallelIterator, IntoParallelIterator, ParallelIterator},
    join, scope,
};

#[cfg(all(not(feature = "multicore"), feature = "batch"))]
pub use serial::IntoParallelIterator;
#[cfg(not(feature = "multicore"))]
pub use serial::{join, scope, IntoParallelRefMutIterator};

/// Single-threaded stand-ins for the parts of `rayon` that this crate uses.
///
/// Without the `multicore` feature there are no threads, so each stand-in runs
/// its work on the calling thread, in the order given, as `maybe-rayon` does
/// without its `threads` feature. The signatures mirror `rayon`'s, so the same
/// callers compile with and without `multicore`.
#[cfg(not(feature = "multicore"))]
mod serial {
    use core::marker::PhantomData;

    /// Runs `oper_a`, then `oper_b`, and returns both results.
    pub fn join<A, B, RA, RB>(oper_a: A, oper_b: B) -> (RA, RB)
    where
        A: FnOnce() -> RA + Send,
        B: FnOnce() -> RB + Send,
        RA: Send,
        RB: Send,
    {
        (oper_a(), oper_b())
    }

    /// A scope in which every spawned task runs before `spawn` returns.
    pub struct Scope<'scope> {
        // Invariant in `'scope`, as `rayon::Scope` is.
        marker: PhantomData<fn(&'scope ()) -> &'scope ()>,
    }

    impl<'scope> Scope<'scope> {
        /// Runs `body` before returning.
        pub fn spawn<BODY>(&self, body: BODY)
        where
            BODY: FnOnce(&Scope<'scope>) + Send + 'scope,
        {
            body(self)
        }
    }

    /// Calls `op` with a [`Scope`], and returns the result of `op`.
    pub fn scope<'scope, OP, R>(op: OP) -> R
    where
        OP: FnOnce(&Scope<'scope>) -> R + Send,
        R: Send,
    {
        op(&Scope {
            marker: PhantomData,
        })
    }

    /// The single-threaded form of `rayon::iter::IntoParallelIterator`.
    #[cfg_attr(not(feature = "batch"), allow(dead_code))]
    pub trait IntoParallelIterator {
        /// The iterator that [`Self::into_par_iter`] returns.
        type Iter: Iterator<Item = Self::Item>;
        /// The type of the items.
        type Item: Send;

        /// Returns an ordinary iterator over the items.
        fn into_par_iter(self) -> Self::Iter;
    }

    impl<I: IntoIterator> IntoParallelIterator for I
    where
        I::Item: Send,
    {
        type Iter = I::IntoIter;
        type Item = I::Item;

        fn into_par_iter(self) -> Self::Iter {
            self.into_iter()
        }
    }

    /// The single-threaded form of `rayon::iter::IntoParallelRefMutIterator`.
    pub trait IntoParallelRefMutIterator<'data> {
        /// The iterator that [`Self::par_iter_mut`] returns.
        type Iter: Iterator<Item = Self::Item>;
        /// The type of the items.
        type Item: Send + 'data;

        /// Returns an ordinary iterator over mutable references to the items.
        fn par_iter_mut(&'data mut self) -> Self::Iter;
    }

    impl<'data, I: 'data + ?Sized> IntoParallelRefMutIterator<'data> for I
    where
        &'data mut I: IntoIterator,
        <&'data mut I as IntoIterator>::Item: Send,
    {
        type Iter = <&'data mut I as IntoIterator>::IntoIter;
        type Item = <&'data mut I as IntoIterator>::Item;

        fn par_iter_mut(&'data mut self) -> Self::Iter {
            self.into_iter()
        }
    }
}

#[cfg(not(feature = "multicore"))]
pub fn current_num_threads() -> usize {
    1
}

// Mirrors the `multicore` re-export above so both configurations expose the same
// name. Its only consumer is `plonk::verifier::batch`, whose import of it is
// itself gated on `multicore`, so nothing references it in this configuration.
#[cfg(not(feature = "multicore"))]
#[allow(dead_code)]
pub trait IndexedParallelIterator: core::iter::Iterator {}

pub trait TryFoldAndReduce<T, E> {
    /// Implements `iter.try_fold().try_reduce()` for `rayon::iter::ParallelIterator`,
    /// falling back on `Iterator::try_fold` when the `multicore` feature flag is
    /// disabled.
    /// The `try_fold_and_reduce` function can only be called by a iter with
    /// `Result<T, E>` item type because the `fold_op` must meet the trait
    /// bounds of both `try_fold` and `try_reduce` from rayon.   
    fn try_fold_and_reduce(
        self,
        identity: impl Fn() -> T + Send + Sync,
        fold_op: impl Fn(T, Result<T, E>) -> Result<T, E> + Send + Sync,
    ) -> Result<T, E>;
}

#[cfg(feature = "multicore")]
impl<T, E, I> TryFoldAndReduce<T, E> for I
where
    T: Send + Sync,
    E: Send + Sync,
    I: maybe_rayon::iter::ParallelIterator<Item = Result<T, E>>,
{
    fn try_fold_and_reduce(
        self,
        identity: impl Fn() -> T + Send + Sync,
        fold_op: impl Fn(T, Result<T, E>) -> Result<T, E> + Send + Sync,
    ) -> Result<T, E> {
        self.try_fold(&identity, &fold_op)
            .try_reduce(&identity, |a, b| fold_op(a, Ok(b)))
    }
}

#[cfg(not(feature = "multicore"))]
impl<T, E, I> TryFoldAndReduce<T, E> for I
where
    I: core::iter::Iterator<Item = Result<T, E>>,
{
    fn try_fold_and_reduce(
        mut self,
        identity: impl Fn() -> T + Send + Sync,
        fold_op: impl Fn(T, Result<T, E>) -> Result<T, E> + Send + Sync,
    ) -> Result<T, E> {
        self.try_fold(identity(), fold_op)
    }
}

pub(crate) trait TheBestReduce {
    type Item;

    /// Combines the best of `std::iter` and `rayon` reductions.
    fn the_best_reduce(
        self,
        identity: impl Fn() -> Self::Item + Send + Sync,
        op: impl Fn(Self::Item, Self::Item) -> Self::Item + Send + Sync,
    ) -> Option<Self::Item>;
}

#[cfg(feature = "multicore")]
impl<I> TheBestReduce for I
where
    I: maybe_rayon::iter::ParallelIterator,
{
    type Item = <Self as maybe_rayon::iter::ParallelIterator>::Item;

    fn the_best_reduce(
        self,
        identity: impl Fn() -> Self::Item + Send + Sync,
        op: impl Fn(Self::Item, Self::Item) -> Self::Item + Send + Sync,
    ) -> Option<Self::Item> {
        Some(self.reduce(identity, op))
    }
}

#[cfg(not(feature = "multicore"))]
impl<I> TheBestReduce for I
where
    I: core::iter::Iterator,
{
    type Item = <Self as core::iter::Iterator>::Item;

    fn the_best_reduce(
        self,
        _: impl Fn() -> Self::Item + Send + Sync,
        f: impl Fn(Self::Item, Self::Item) -> Self::Item + Send + Sync,
    ) -> Option<Self::Item> {
        self.reduce(f)
    }
}
