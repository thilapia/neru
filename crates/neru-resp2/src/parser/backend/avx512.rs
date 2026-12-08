use crate::parser::backend::{Backend, scalar_search};
use std::arch::x86_64::{_mm512_cmpeq_epi8_mask, _mm512_loadu_si512, _mm512_set1_epi8};

pub(crate) struct Avx512Backend;

impl Backend for Avx512Backend {
    fn detect() -> Option<Self> {
        (is_x86_feature_detected!("avx512f") && is_x86_feature_detected!("avx512bw"))
            .then_some(Self)
    }

    fn find_line_break(&self, input: &[u8]) -> Option<usize> {
        if input.len() < 64 {
            return scalar_search(input);
        }

        // SAFETY: `Self::detect` already makes sure that the extensions required are available.
        unsafe { avx512_search(input) }
    }
}

#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn avx512_search(input: &[u8]) -> Option<usize> {
    let cr = _mm512_set1_epi8(b'\r' as i8);
    let lf = _mm512_set1_epi8(b'\n' as i8);
    let mut chunks = input.chunks_exact(64);

    for (block, bytes) in chunks.by_ref().enumerate() {
        // SAFETY: `bytes` contains 64 initialized bytes. `loadu` permits unaligned inputs.
        let data = unsafe { _mm512_loadu_si512(bytes.as_ptr().cast()) };
        let hits = _mm512_cmpeq_epi8_mask(data, cr) | _mm512_cmpeq_epi8_mask(data, lf);

        if hits != 0 {
            return Some(block * 64 + hits.trailing_zeros() as usize);
        }
    }

    let tail = chunks.remainder();
    scalar_search(tail).map(|index| input.len() - tail.len() + index)
}

#[cfg(test)]
mod tests {
    use super::{Avx512Backend, Backend};

    #[test]
    fn returns_none_without_a_line_break() {
        let Some(backend) = Avx512Backend::detect() else {
            return;
        };

        assert_eq!(backend.find_line_break(b""), None);
        assert_eq!(backend.find_line_break(b"PONG"), None);
        assert_eq!(backend.find_line_break(&[0xff; 129]), None);
    }

    #[test]
    fn finds_each_delimiter_across_vector_boundaries_and_in_the_tail() {
        let Some(backend) = Avx512Backend::detect() else {
            return;
        };

        let mut input = [b'x'; 130];
        for index in [0, 63, 64, 127, 128, 129] {
            for delimiter in *b"\r\n" {
                input[index] = delimiter;
                assert_eq!(
                    backend.find_line_break(&input),
                    Some(index),
                    "delimiter {delimiter:#04x} at index {index}"
                );
                input[index] = b'x';
            }
        }
    }

    #[test]
    fn returns_the_first_delimiter_even_when_it_is_a_bare_lf() {
        let Some(backend) = Avx512Backend::detect() else {
            return;
        };

        let mut input = [b'x'; 128];
        input[6] = b'\n';
        input[10] = b'\r';
        input[11] = b'\n';
        input[80] = b'\r';

        assert_eq!(backend.find_line_break(&input), Some(6));
    }

    #[test]
    fn uses_offsets_relative_to_the_slice() {
        let Some(backend) = Avx512Backend::detect() else {
            return;
        };

        let mut input = [b'x'; 130];
        input[0] = b'\r';
        input[65] = b'\n';

        assert_eq!(backend.find_line_break(&input[1..129]), Some(64));
        assert_eq!(backend.find_line_break(&input[2..66]), Some(63));
    }
}
