// Scale by the limiting side. Use a wide integer for half-up rounding,
// including exact half units that binary floating point can round down.
pub(crate) fn fit(w: u32, h: u32, width: u32, height: u32) -> (u32, u32) {
    let across = u64::from(width) * u64::from(h);
    let down = u64::from(height) * u64::from(w);
    let round = |n: u64, d: u32| ((n + u64::from(d / 2)) / u64::from(d)).max(1) as u32;
    if across <= down {
        (width, round(across, w))
    } else {
        (round(down, h), height)
    }
}
