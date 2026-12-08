mod cpu;

#[cfg(all(feature = "avx512", target_arch = "x86_64"))]
mod avx512;
#[cfg(all(feature = "avx512", target_arch = "x86_64"))]
pub(super) use avx512::Avx512Backend;

#[cfg(all(feature = "neon", target_arch = "aarch64"))]
mod neon;
#[cfg(all(feature = "neon", target_arch = "aarch64"))]
pub(super) use neon::NeonBackend;

pub(super) use cpu::{CpuBackend, scalar_search};

/// Finds line breaks using scalar code or a CPU-specific SIMD backend.
pub(super) trait Backend: Sized {
    /// Try to initialize the backend and return an instance to it.
    fn detect() -> Option<Self>;

    /// Returns the index of the first `\r` or `\n`, if present.
    fn find_line_break(&self, input: &[u8]) -> Option<usize>;
}
