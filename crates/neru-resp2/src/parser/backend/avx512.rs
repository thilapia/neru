use crate::parser::backend::{Backend, scalar_search};
use std::arch::x86_64::{
    _mm_cmpeq_epi8_mask, _mm_loadu_si128, _mm_set1_epi8, _mm256_cmpeq_epi8_mask,
    _mm256_loadu_si256, _mm256_set1_epi8, _mm512_cmpeq_epi8_mask, _mm512_loadu_si512,
    _mm512_set1_epi8,
};

/// Finds CR or LF using 64-byte AVX-512BW scans and optional 16- or 32-byte AVX-512VL scans.
pub(crate) struct Avx512Backend {
    has_vl: bool,
}

impl Backend for Avx512Backend {
    fn detect() -> Option<Self> {
        (is_x86_feature_detected!("avx512f") && is_x86_feature_detected!("avx512bw")).then(|| {
            Self {
                has_vl: is_x86_feature_detected!("avx512vl"),
            }
        })
    }

    fn find_line_break(&self, input: &[u8]) -> Option<usize> {
        let (blocks, tail) = input.split_at(input.len() / 64 * 64);
        if !blocks.is_empty() {
            // SAFETY: detect() checks for AVX-512F and AVX-512BW before construction.
            if let Some(index) = unsafe { avx512_search(blocks) } {
                return Some(index);
            }
        }

        let hit = if self.has_vl && tail.len() >= 16 {
            // SAFETY: detect() records AVX-512VL support in has_vl.
            unsafe { avx512vl_search(tail) }
        } else {
            scalar_search(tail)
        };

        hit.map(|index| blocks.len() + index)
    }
}

#[target_feature(enable = "avx512f,avx512bw")]
unsafe fn avx512_search(input: &[u8]) -> Option<usize> {
    let cr = _mm512_set1_epi8(b'\r' as i8);
    let lf = _mm512_set1_epi8(b'\n' as i8);
    for (block, bytes) in input.as_chunks::<64>().0.iter().enumerate() {
        // SAFETY: `bytes` contains 64 initialized bytes. `loadu` permits unaligned inputs.
        let data = unsafe { _mm512_loadu_si512(bytes.as_ptr().cast()) };
        let hits = _mm512_cmpeq_epi8_mask(data, cr) | _mm512_cmpeq_epi8_mask(data, lf);

        if hits != 0 {
            return Some(block * 64 + hits.trailing_zeros() as usize);
        }
    }

    None
}

#[target_feature(enable = "avx512f,avx512bw,avx512vl")]
unsafe fn avx512vl_search(input: &[u8]) -> Option<usize> {
    let mut offset = 0;
    if input.len() >= 32 {
        // SAFETY: The remaining slice has at least 32 initialized bytes.
        let data = unsafe { _mm256_loadu_si256(input.as_ptr().cast()) };
        let hits = _mm256_cmpeq_epi8_mask(data, _mm256_set1_epi8(b'\r' as i8))
            | _mm256_cmpeq_epi8_mask(data, _mm256_set1_epi8(b'\n' as i8));
        if hits != 0 {
            return Some(hits.trailing_zeros() as usize);
        }
        offset = 32;
    }

    if input.len() - offset >= 16 {
        // SAFETY: The remaining slice has at least 16 initialized bytes.
        let data = unsafe { _mm_loadu_si128(input[offset..].as_ptr().cast()) };
        let hits = _mm_cmpeq_epi8_mask(data, _mm_set1_epi8(b'\r' as i8))
            | _mm_cmpeq_epi8_mask(data, _mm_set1_epi8(b'\n' as i8));
        if hits != 0 {
            return Some(offset + hits.trailing_zeros() as usize);
        }
        offset += 16;
    }

    scalar_search(&input[offset..]).map(|index| offset + index)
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

    #[test]
    fn finds_delimiters_in_narrow_vectors_and_after_wide_blocks() {
        let Some(backend) = Avx512Backend::detect() else {
            return;
        };
        let without_vl = Avx512Backend { has_vl: false };

        let mut storage = [0xff; 128];
        for len in [15, 16, 17, 31, 32, 33, 47, 48, 49, 63, 64, 80, 96, 112, 127] {
            let input = &mut storage[1..1 + len];
            for scanner in [&backend, &without_vl] {
                assert_eq!(scanner.find_line_break(input), None, "len {len}");
                for index in 0..len {
                    for delimiter in *b"\r\n" {
                        input[index] = delimiter;
                        assert_eq!(
                            scanner.find_line_break(input),
                            Some(index),
                            "len {len}, index {index}, delimiter {delimiter:#04x}"
                        );
                    }
                    input[index] = 0xff;
                }
            }
        }
    }
}
