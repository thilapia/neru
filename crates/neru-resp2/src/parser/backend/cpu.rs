use super::Backend;

/// Scalar fallback and baseline for SIMD benchmarks.
pub(in crate::parser) struct CpuBackend;

impl Backend for CpuBackend {
    fn detect() -> Option<Self> {
        Some(Self)
    }

    fn find_line_break(&self, input: &[u8]) -> Option<usize> {
        scalar_search(input)
    }
}

pub(in crate::parser) fn scalar_search(input: &[u8]) -> Option<usize> {
    input.iter().position(|&byte| matches!(byte, b'\r' | b'\n'))
}

#[cfg(test)]
mod tests {
    use super::{Backend, CpuBackend};

    #[test]
    fn scalar_backend_is_always_available_and_finds_the_first_break() {
        let backend = CpuBackend::detect().expect("scalar backend is always available");

        assert_eq!(backend.find_line_break(b""), None);
        assert_eq!(backend.find_line_break(b"no line break"), None);
        assert_eq!(backend.find_line_break(b"a\nb\r\n"), Some(1));
        assert_eq!(backend.find_line_break(b"abc\r\n"), Some(3));
    }
}
