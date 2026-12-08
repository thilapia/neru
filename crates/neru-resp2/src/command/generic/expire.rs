pub struct ExpireCmd<'a> {
    key: &'a [u8],
    seconds: u64,
    arg: u8,
}

pub enum ExpireCmdAttr {
    Nx,
    Xx,
    Gt,
    Lt,
}
