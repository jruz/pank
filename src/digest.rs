pub const SEED: u64 = 0xcbf2_9ce4_8422_2325;

#[must_use]
pub fn extend(hash: u64, text: &str) -> u64 {
    let bytes = text.as_bytes();
    extend_bytes(hash, bytes)
}

pub fn extend_bytes(hash: u64, data: &[u8]) -> u64 {
    data.iter().copied().fold(hash, |current, byte| {
        (current ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

pub async fn file(path: &std::path::Path) -> std::io::Result<String> {
    use tokio::io::AsyncReadExt as _;
    let mut file = tokio::fs::File::open(path).await?;
    let mut buffer = [0_u8; 8192];
    let mut hash = SEED;
    loop {
        let count = file.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        let data = buffer
            .get(..count)
            .ok_or_else(|| std::io::Error::other("Invalid file read length"))?;
        hash = extend_bytes(hash, data);
    }
    let value = hex(hash);
    Ok(value)
}

#[must_use]
pub fn hex(hash: u64) -> String {
    format!("{hash:016x}")
}

#[must_use]
pub fn text(value: &str) -> String {
    let hash = extend(SEED, value);
    hex(hash)
}
