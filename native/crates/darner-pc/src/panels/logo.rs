//! Visix's logo for the menu and the counter: the launcher's picture (`logo.bgra`, 128 x 128, blue, green, red, and how much it covers).
const SIDE: u32 = 128;
static PICTURE: &[u8] = include_bytes!("logo.bgra");

/// The logo `side` pixels wide and high, in the same order. (Each pixel is the mean of what of the picture lies under it.)
pub(super) fn at(side: u32) -> Vec<u8> {
    let side = side.max(1);
    let (step, parts) = (SIDE as f32 / side as f32, (SIDE.div_ceil(side) + 1).min(16));
    let mut out = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let (mut sum, mut covers) = ([0f32; 3], 0f32);
            for i in 0..parts * parts {
                let of = |n: u32, part: u32| (((n as f32 + (part as f32 + 0.5) / parts as f32) * step) as u32).min(SIDE - 1);
                let from = ((of(y, i / parts) * SIDE + of(x, i % parts)) * 4) as usize;
                let much = f32::from(PICTURE[from + 3]);
                covers += much;
                sum.iter_mut().zip(&PICTURE[from..]).for_each(|(s, &c)| *s += f32::from(c) * much);
            }
            out.extend(sum.map(|s| (s / covers.max(1.0)).round() as u8));
            out.push((covers / (parts * parts) as f32).round() as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_round_and_as_large_as_is_asked() {
        assert_eq!(PICTURE.len(), (SIDE * SIDE * 4) as usize);
        for side in [1, 26, 60, 128, 200] {
            let logo = at(side);
            assert_eq!(logo.len(), (side * side * 4) as usize);
            let covers = |x: u32, y: u32| logo[((y * side + x) * 4 + 3) as usize];
            assert!(side == 1 || (covers(0, 0) < 40 && covers(side / 2, side / 2) == 255), "{side}");
        }
    }
}
