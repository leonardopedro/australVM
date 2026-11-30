// The independent oracle for `run_demo.sh`: read the same records, sum the
// integers after `=`, and write `count=<n> total=<t>` in the same shape the
// Rust library renders. It shares no code with `kvlib.rs`.
//
// usage: reference <input> <output>

use std::io::Write;

fn main() {
    let mut args = std::env::args().skip(1);
    let input = args.next().expect("input path");
    let output = args.next().expect("output path");
    let text = std::fs::read_to_string(&input).expect("read input");
    let mut count = 0u64;
    let mut total = 0u64;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((_, raw)) = line.split_once('=') {
            if let Ok(value) = raw.trim().parse::<u64>() {
                count += 1;
                total += value;
            }
        }
    }
    let mut file = std::fs::File::create(&output).expect("create output");
    write!(file, "count={count} total={total}\n").expect("write output");
}
