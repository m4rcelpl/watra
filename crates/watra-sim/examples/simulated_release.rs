//! `simulated_release NUMBER DIR`: writes a release that only simulated devices take, for work on the front end.
//! Give the directory to the hub with `--releases`, or choose the file in the panel.

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(number), Some(dir)) = (args.next().and_then(|n| n.parse().ok()), args.next()) else {
        panic!("usage: simulated_release NUMBER DIR");
    };
    let image: Vec<u8> = (0..400_000u32).map(|i| (i.wrapping_mul(i ^ number) >> 9) as u8).collect();
    std::fs::write(format!("{dir}/Symulator-{number}.watra"), watra_sim::release(number, &image))
}
