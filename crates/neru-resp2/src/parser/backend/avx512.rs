use crate::parser::backend::Backend;

pub(crate) struct Avx512Backend;

impl Backend for Avx512Backend {
    fn find_line_break(&self, input: &[u8]) -> Option<usize> {
        None
    }
}
