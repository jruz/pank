pub const LIMIT: u64 = 0x0001_0000;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Integer(#[from] std::num::TryFromIntError),
    #[error("Tool output exceeds 65536 bytes")]
    Limit,
}

pub fn text(bytes: &[u8]) -> Result<String, Error> {
    let bytes_len = bytes.len();
    if u64::try_from(bytes_len)? > LIMIT {
        return Err(Error::Limit);
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let text_len = text.len();
    if u64::try_from(text_len)? > LIMIT {
        return Err(Error::Limit);
    }
    Ok(text)
}
