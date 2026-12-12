//! Example of a compiled plugin. The agent looks for the marker `PLUGIN_NAME=<NAME>` inside the
//! file, so a compiled program must keep it in its binary: `#[used]` makes sure it is not
//! optimized away.

#[used]
static PLUGIN_NAME: [u8; 22] = *b"PLUGIN_NAME=PROCESSES\n";

const WARNING: usize = 500;
const CRITICAL: usize = 1000;

fn main() {
    // Every process has a numeric directory in /proc (Linux).
    let Ok(entries) = std::fs::read_dir("/proc") else {
        println!("cannot read /proc");
        std::process::exit(3);
    };
    let count = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))
        .count();
    let state = if count >= CRITICAL { 2 } else if count >= WARNING { 1 } else { 0 };
    println!("{count} processes | processes={count};{WARNING};{CRITICAL};0");
    std::process::exit(state);
}
