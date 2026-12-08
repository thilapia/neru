use super::{Backend, scalar_search};
use core::arch::aarch64::{vceqq_u8, vdupq_n_u8, vld1q_u8, vmaxvq_u8, vorrq_u8};

/// Finds the first CR or LF in 16-byte NEON blocks, with a scalar tail.
pub(crate) struct NeonBackend {
    _checked: (),
}

impl Backend for NeonBackend {
    fn detect() -> Option<Self> {
        std::arch::is_aarch64_feature_detected!("neon").then_some(Self { _checked: () })
    }

    fn find_line_break(&self, input: &[u8]) -> Option<usize> {
        if input.len() < 16 {
            return scalar_search(input);
        }

        // SAFETY: detect() checks for NEON before constructing this backend.
        unsafe { neon_search(input) }
    }
}

#[target_feature(enable = "neon")]
unsafe fn neon_search(input: &[u8]) -> Option<usize> {
    let cr = vdupq_n_u8(b'\r');
    let lf = vdupq_n_u8(b'\n');
    let mut chunks = input.chunks_exact(16);

    for (block, bytes) in chunks.by_ref().enumerate() {
        // SAFETY: Every chunk contains 16 initialized bytes, and byte loads permit unaligned input.
        let data = unsafe { vld1q_u8(bytes.as_ptr()) };
        let hits = vorrq_u8(vceqq_u8(data, cr), vceqq_u8(data, lf));

        if vmaxvq_u8(hits) != 0 {
            return scalar_search(bytes).map(|index| block * 16 + index);
        }
    }

    let tail = chunks.remainder();
    scalar_search(tail).map(|index| input.len() - tail.len() + index)
}

#[cfg(test)]
mod tests {
    use super::{Backend, NeonBackend};

    #[test]
    fn finds_cr_and_lf_at_every_offset_in_a_sliced_buffer() {
        let Some(backend) = NeonBackend::detect() else {
            return;
        };

        let mut storage = [0xff; 36];
        storage[0] = b'\r';
        storage[35] = b'\n';

        let input = &mut storage[1..35];
        assert_eq!(backend.find_line_break(input), None);

        for index in 0..input.len() {
            for delimiter in [b'\r', b'\n'] {
                input[index] = delimiter;
                assert_eq!(
                    backend.find_line_break(input),
                    Some(index),
                    "delimiter {delimiter:#04x} at index {index}"
                );
                input[index] = 0xff;
            }
        }
    }

    #[test]
    fn returns_the_first_delimiter_on_short_and_long_inputs() {
        let Some(backend) = NeonBackend::detect() else {
            return;
        };

        assert_eq!(backend.find_line_break(b"a\n\r"), Some(1));
        assert_eq!(backend.find_line_break(b"123456789012345\n\r\n"), Some(15));
    }
}
