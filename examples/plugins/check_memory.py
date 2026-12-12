#!/usr/bin/env python3
# PLUGIN_NAME=MEMORY_AVAILABLE
# PLUGIN_INTERVAL=60
#
# Example plugin (Linux): available memory from /proc/meminfo.
# Exit codes: 0 OK, 1 WARNING, 2 CRITICAL, 3 UNKNOWN. Perfdata after "|" becomes metrics.
import sys

WARNING, CRITICAL = 20.0, 10.0  # percent available

try:
    info = {}
    with open("/proc/meminfo") as f:
        for line in f:
            key, value = line.split(":", 1)
            info[key] = int(value.split()[0]) * 1024
    total, available = info["MemTotal"], info["MemAvailable"]
except (OSError, KeyError, ValueError) as e:
    print(f"cannot read /proc/meminfo: {e}")
    sys.exit(3)

pct = available * 100.0 / total
state = 2 if pct <= CRITICAL else 1 if pct <= WARNING else 0
print(f"{pct:.1f}% memory available ({available / 2**30:.2f} GiB of {total / 2**30:.2f} GiB)"
      f" | available={pct:.1f}%;{WARNING};{CRITICAL};0;100")
sys.exit(state)
