pub const SEED: u64 = 0xcbf2_9ce4_8422_2325;

#[must_use]
pub fn extend(hash: u64, text: &str) -> u64 {
    text.bytes().fold(hash, |current, byte| {
        (current ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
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
