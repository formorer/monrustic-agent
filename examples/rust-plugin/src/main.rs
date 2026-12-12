//! Example of a compiled plugin. The agent looks for the marker `PLUGIN_NAME=<NAME>` inside the
//! file, so a compiled program must keep it in its binary: `#[used]` makes sure it is not
//! optimized away.

#[used]
static PLUGIN_NAME: [u8; 19] = *b"PLUGIN_NAME=UPTIME\n";

fn main() {
    let raw = std::fs::read_to_string("/proc/uptime").unwrap_or_default();
    let Some(seconds) = raw.split_whitespace().next().and_then(|s| s.parse::<f64>().ok()) else {
        println!("cannot read /proc/uptime");
        std::process::exit(3);
    };
    let days = seconds / 86400.0;
    // Recently rebooted hosts are worth a look.
    let state = if seconds < 600.0 { 1 } else { 0 };
    println!("Up for {days:.1} days | uptime={seconds:.0}s");
    std::process::exit(state);
}
