use crate::parser::backend::Backend;

pub(crate) struct NeonBackend;

impl Backend for NeonBackend {
    fn find_line_break(&self, input: &[u8]) -> Option<usize> {
        None
    }
}