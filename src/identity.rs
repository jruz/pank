pub fn create() -> Result<String, getrandom::Error> {
    let high = getrandom::u64()?;
    let low = getrandom::u64()?;
    let random = (u128::from(high) << 64_u32) | u128::from(low);
    let uuid = (random & !(0xf000_0000_0000_0000_0000 | 0xc000_0000_0000_0000))
        | 0x4000_8000_0000_0000_0000;
    let id = format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        uuid >> 96_u32,
        (uuid >> 80_u32) & 0xffff,
        (uuid >> 64_u32) & 0xffff,
        (uuid >> 48_u32) & 0xffff,
        uuid & 0xffff_ffff_ffff
    );
    Ok(id)
}
