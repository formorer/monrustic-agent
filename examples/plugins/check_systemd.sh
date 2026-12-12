#!/bin/sh
# PLUGIN_NAME=SYSTEMD_UNITS
#
# Example plugin (Linux with systemd): CRITICAL when units failed.
command -v systemctl >/dev/null 2>&1 || { echo "systemctl not found"; exit 3; }
failed=$(systemctl list-units --state=failed --no-legend --plain | awk '{print $1}')
count=$(printf '%s' "$failed" | grep -c .)
if [ "$count" -gt 0 ]; then
    echo "$count failed units | failed=$count;;1"
    echo "$failed"
    exit 2
fi
echo "No failed units | failed=0;;1"
exit 0
