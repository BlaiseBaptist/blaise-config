#!/bin/sh
# swayidle's suspend timeout: suspend only on battery. On AC (dock or charger)
# the machine stays up; the display still blanks on its own timeout.
for ac in /sys/class/power_supply/*/; do
	[ "$(cat "$ac/type" 2>/dev/null)" = Mains ] || continue
	[ "$(cat "$ac/online" 2>/dev/null)" = 1 ] && exit 0
done
exec systemctl --check-inhibitors=yes suspend
