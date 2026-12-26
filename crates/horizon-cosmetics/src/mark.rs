/// Mint N for eight-pixel player names (x, y, width, height, ARGB).
pub const MARK: [(u8, u8, u8, u8, u32); 5] = [
    (0, 1, 2, 6, 0xFF61_C9B0),
    (6, 1, 2, 6, 0xFF39_A78F),
    (2, 1, 1, 3, 0xFF8E_E6D1),
    (3, 3, 2, 2, 0xFF61_C9B0),
    (5, 4, 1, 3, 0xFF39_A78F),
];

/// The mark as 8×8 RGBA texels, rows from the top.
pub fn texels() -> [[u8; 4]; 64] {
    let mut out = [[0; 4]; 64];
    for (x, y, w, h, argb) in MARK {
        let [a, r, g, b] = argb.to_be_bytes();
        for yy in y..y + h {
            for xx in x..x + w {
                out[usize::from(yy) * 8 + usize::from(xx)] = [r, g, b, a];
            }
        }
    }
    out
}
