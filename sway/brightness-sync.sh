#!/bin/sh
# Mirror the built-in panel's backlight onto external monitors.
#
# Brightness is changed from several places (the XF86MonBrightness keys,
# waybar's backlight scroll and click), all of which only drive
# intel_backlight through brightnessctl. Rather than wrap each of them, poll
# the sysfs value and push it to every external display. A ddcutil write takes
# ~100 ms per monitor, so a burst of scroll steps collapses into one write of
# the latest value on the next pass.
#
# An external at DDC 0 is still brighter than the panel at its minimum, so the
# panel's range is split at T percent:
#   below T:  DDC stays 0 and wl-gammarelay-rs dims the externals from G0 to 1.0
#   T to 100: gamma stays 1.0 and DDC goes from 0 to 100
# G0 and T are tuned by eye; override them with BRIGHTNESS_SYNC_G0/_T.
#
# ddcutil's udev rule tags the i2c buses uaccess, so no group is needed. The
# display list is re-detected whenever a DRM connector's status changes (dock
# plugged or pulled), and the current level is applied to whatever is new.
#
# DDC brightness 0 keeps external monitors on at their minimum brightness.
# Output power is managed separately by swayidle and wake-outputs.sh.
log() { logger -t brightness-sync "$*"; }

command -v ddcutil >/dev/null || { log "ddcutil not installed"; exit 1; }

bl=/sys/class/backlight/intel_backlight
[ -d "$bl" ] || exit 0
max=$(cat "$bl/max_brightness")

G0=${BRIGHTNESS_SYNC_G0:-0.6}
T=${BRIGHTNESS_SYNC_T:-10}

# Only "Display N" blocks; the panel shows up as an "Invalid display".
detect() {
	ddcutil detect --terse 2>/dev/null |
		awk '/^Display / { ok = 1 } /^Invalid display/ { ok = 0 }
			ok && sub(/^ *I2C bus: *\/dev\/i2c-/, "") { print }'
}

connectors() { cat /sys/class/drm/card*-*/status 2>/dev/null | tr '\n' ' '; }

externals() {
	swaymsg -t get_outputs -r |
		jq -r '.[] | select(.active and (.name | startswith("eDP") | not)) | .name'
}

set_gamma() {
	for o in $(externals); do
		busctl --user set-property rs.wl-gammarelay "/outputs/$(echo "$o" | tr - _)" \
			rs.wl.gammarelay Brightness d "$1" >/dev/null 2>&1 ||
			log "gamma $1 failed on $o"
	done
}

# Wait up to 10 s for the gamma daemon started by sway.
i=0
until busctl --user status rs.wl-gammarelay >/dev/null 2>&1 || [ $i -ge 20 ]; do
	sleep 0.5; i=$((i + 1))
done

buses=$(detect)
log "displays on i2c buses: ${buses:-none}"
conn=$(connectors)
last=

while :; do
	now=$(connectors)
	if [ "$now" != "$conn" ]; then
		conn=$now
		# Give the monitor time to come out of standby and answer DDC.
		sleep 3
		buses=$(detect)
		log "connectors changed, displays on i2c buses: ${buses:-none}"
		last=
	fi
	pct=$(( ($(cat "$bl/brightness") * 100 + max / 2) / max ))
	if [ -n "$buses" ] && [ "$pct" != "$last" ]; then
		if [ "$pct" -lt "$T" ]; then
			ddc=0
			gamma=$(awk -v g="$G0" -v p="$pct" -v t="$T" 'BEGIN { printf "%.3f", g + (1 - g) * p / t }')
		else
			ddc=$(( (pct - T) * 100 / (100 - T) ))
			gamma=1
		fi
		set_gamma "$gamma"
		for b in $buses; do
			ddcutil --bus "$b" --noverify setvcp 10 "$ddc" >/dev/null 2>&1 ||
				log "setvcp 10 $ddc failed on i2c-$b" &
		done
		wait
	fi
	last=$pct
	sleep 0.3
done
