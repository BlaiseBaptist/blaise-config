#!/bin/sh
# Brightness for external monitors over DDC/CI (the desktops have no backlight).
#
#   ddc-brightness.sh            print waybar JSON for the current level
#   ddc-brightness.sh up|down    step all monitors by $step percent
#   ddc-brightness.sh set N      set all monitors to N percent
#
# A ddcutil write takes ~100-350 ms per monitor, far slower than a burst of
# wheel ticks. So a step only updates a state file and signals waybar (the bar
# changes instantly); one background worker per monitor then pushes the latest
# value until it stops changing, so a burst of scroll events collapses into one
# or two DDC writes and a slow monitor doesn't hold up the others.
#
# bigarch's Dell E198WFP drops over half of its DDC transactions. ddcutil calls
# it an "Invalid display", and a write can report success without taking effect.
# So those displays are included, ddcutil's own checks are skipped, and each
# level is read back and sent again until it sticks.
#
# ddcutil's udev rule tags the i2c buses uaccess, so no group is needed.
set -eu

step=5
signal=9 # keep in sync with "signal" in modules.jsonc

dir=${XDG_RUNTIME_DIR:?XDG_RUNTIME_DIR is not set}/ddc-brightness
mkdir -p "$dir"
value_file=$dir/value
buses_file=$dir/buses

ddc() {
	bus=$1
	shift
	ddcutil --bus "$bus" --skip-ddc-checks --sleep-multiplier 1 "$@" 2>/dev/null
}

# Print a monitor's level, or nothing if it doesn't answer in 5 tries.
read_level() {
	for _ in 1 2 3 4 5; do
		level=$(ddc "$1" getvcp 10 --terse | awk '$3 == "C" { print $4 }')
		[ -z "$level" ] || { printf '%s' "$level"; return; }
	done
}

detect_buses() {
	# Every display except laptop panels, which have no DDC.
	ddcutil detect --terse 2>/dev/null |
		awk '/^[^ ]/ { ok = /^(Display |Invalid display)/; bus = "" }
			ok && /I2C bus:/ { bus = $NF; sub(/.*i2c-/, "", bus) }
			ok && bus != "" && /DRM.connector:/ && !/-(eDP|LVDS|DSI)-/ { print bus }' >"$buses_file.$$"
	mv "$buses_file.$$" "$buses_file"
}

# Detection can miss a monitor while sway is starting or reloading, so look
# again if fewer were found than are connected.
complete_buses() {
	connected=$(grep -lx connected /sys/class/drm/card*-*/status 2>/dev/null |
		grep -cvE -- '-(eDP|LVDS|DSI)-') || true
	[ "$(buses | wc -l)" -ge "$connected" ] || detect_buses
}

buses() {
	# Only "Display N" blocks; laptop panels show up as "Invalid display".
	ddcutil detect --terse 2>/dev/null |
		awk '/^Display / { ok = 1 } /^Invalid display/ { ok = 0 }
			ok && sub(/^ *I2C bus: *\/dev\/i2c-/, "") { print }' >"$buses_file"
}

buses() {
	[ -s "$buses_file" ] || detect_buses
	cat "$buses_file"
}

clamp() {
	v=$1
	case "$v" in -*) v=0 ;; *[!0-9]*|'') v=100 ;; esac
	[ "$v" -le 100 ] || v=100
	printf '%s' "$v"
}

current() {
	if [ ! -s "$value_file" ]; then
		v=
		for b in $(buses); do
			v=$(read_level "$b")
			[ -z "$v" ] || break
		done
		clamp "${v:-100}" >"$value_file"
	fi
	cat "$value_file"
}

# Push $value_file to one monitor until it holds the latest value.
worker() {
	# One worker per monitor; later steps just update $value_file.
	exec 8>"$dir/apply-$1.lock"
	flock -n 8 || return 0
	applied=
	last=
	while v=$(cat "$value_file") && [ "$v" != "$applied" ]; do
		[ "$v" = "$last" ] || { last=$v; tries=8; }
		[ "$tries" -gt 0 ] || return 1
		tries=$((tries - 1))
		ddc "$1" --noverify setvcp 10 "$v" >/dev/null || continue
		# Mid-burst: skip the check and send the newer value.
		[ "$(cat "$value_file")" = "$v" ] || continue
		[ "$(read_level "$1")" != "$v" ] || applied=$v
	done
}

apply() {
	complete_buses
	for retry in 1 0; do
		pids=
		for b in $(buses); do
			worker "$b" &
			pids="$pids $!"
		done
		failed=
		for p in $pids; do wait "$p" || failed=1; done
		[ -n "$failed" ] || return 0
		# A monitor was unplugged or swapped: re-detect and retry once (a
		# monitor in standby may not answer DDC).
		[ "$retry" = 0 ] || detect_buses
	done
}

# change +N | -N | N
change() {
	exec 9>"$dir/value.lock"
	flock -x 9
	case "$1" in
	[+-]*) new=$(($(current) $1)) ;;
	*) new=$1 ;;
	esac
	# Renamed into place so a worker never reads it half-written.
	clamp "$new" >"$value_file.new"
	mv "$value_file.new" "$value_file"
	flock -u 9
	pkill -RTMIN+"$signal" -x waybar || true
	apply
}

case "${1:-show}" in
up) change "+$step" ;;
down) change "-$step" ;;
set) change "${2:?usage: $0 set PERCENT}" ;;
show)
	v=$(current)
	n=$(buses | wc -l)
	printf '{"text":"%s%%","percentage":%s,"tooltip":"Monitor brightness: %s%% (%s display%s, DDC/CI)\\nScroll to change, click for 85%%"}\n' \
		"$v" "$v" "$v" "$n" "$([ "$n" -eq 1 ] || echo s)"
	;;
*) echo "usage: $0 [show|up|down|set PERCENT]" >&2; exit 2 ;;
esac
