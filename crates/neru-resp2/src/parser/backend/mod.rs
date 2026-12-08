mod avx512;
mod neon;

pub(super) use avx512::Avx512Backend;
pub(super) use neon::NeonBackend;

/// Interface for the Parser over an abstract SIMD backend for faster CRLF scanning.
///
/// Currently, Neru supports only two backends: `AVX512` and `NEON`.
pub(super) trait Backend {
    /// Returns the index of the first `\r` or `\n`, if present.
    fn find_line_break(&self, input: &[u8]) -> Option<usize>;
}
