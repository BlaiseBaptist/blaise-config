#!/usr/bin/env bash

display_text=""

while read -r line; do
[ -z "$line" ] && continue

# Extract the MAC address safely from the second column
mac=$(echo "$line" | awk '{print $2}')

info=$(bluetoothctl info "$mac" 2>/dev/null)

if echo "$info" | grep -q "Connected: yes"; then

name=$(echo "$info" | grep "Name:" | cut -d':' -f2- | xargs)

# FIX: Isolate the "Battery" line first, THEN extract the numbers inside the parentheses
battery=$(echo "$info" | grep "Battery Percentage:" | grep -oE '\([0-9]+\)' | tr -d '()')

# Fallback for devices using older BlueZ string structures without parentheses
if [ -z "$battery" ]; then
battery=$(echo "$info" | grep "Battery Percentage:" | grep -oE '[0-9]+' | head -n 1)
fi

# Assign clean hardware type icons
name_lower=$(echo "$name" | tr '[:upper:]' '[:lower:]')
if [[ "$name_lower" =~ "headphone" || "$name_lower" =~ "headset" || "$name_lower" =~ "qc" || "$name_lower" =~ "bose" || "$name_lower" =~ "buds" ]]; then
icon="🎧"
elif [[ "$name_lower" =~ "mouse" ]]; then
icon="🖱️"
elif [[ "$name_lower" =~ "keyboard" ]]; then
icon="⌨️"
else
icon=""
fi

if [ -n "$battery" ]; then
display_text+="$icon $battery%  "
else
display_text+="$icon  "
fi
fi
done < <(bluetoothctl devices)

# Mouse on a 2.4G receiver, which BlueZ can't see. Only on boxes with the
# mouse-battery tool (~/.config/mouse-battery). Ask at most every 5 minutes so
# polling doesn't keep the mouse awake; while it sleeps, show the last reading.
# On its cable (status=1) the mouse's percentage races up to 95 within minutes
# whatever the real charge, so estimate it from the voltage instead, and ask
# every minute to notice the unplug. Every reading is logged, to check the
# percentage against the voltage.
mouse_battery="$HOME/.local/bin/mouse-battery"

# Charge estimated from the voltage while charging, to the nearest 5%. Charging
# lifts the voltage by about 170 mV: 3937 mV at 60% became 4107 mV. The other
# points are a typical lithium cell's curve plus that. At 4200 mV the charger
# holds the voltage, which then says nothing more, hence "80%+".
charging_percent() {
local mv=$1 points=(3440 0 3860 10 3940 30 4010 45 4107 60 4200 80) i v0 p0 v1 p1
((mv <= points[0])) && { echo "0%"; return; }
((mv >= 4200)) && { echo "80%+"; return; }
for ((i = 2; i < ${#points[@]}; i += 2)); do
v0=${points[i-2]} p0=${points[i-1]} v1=${points[i]} p1=${points[i+1]}
if ((mv <= v1)); then
echo "$(((p0 + (p1 - p0) * (mv - v0) / (v1 - v0) + 2) / 5 * 5))%"
return
fi
done
}

if [ -x "$mouse_battery" ]; then
cache="${XDG_RUNTIME_DIR:-/tmp}/mouse-battery"
log="${XDG_STATE_HOME:-$HOME/.local/state}/mouse-battery.log"
max_age=5
grep -q "status=1" "$cache" 2>/dev/null && max_age=1
if [ -z "$(find "$cache" -mmin "-$max_age" 2>/dev/null)" ]; then
reading=$(timeout 3 "$mouse_battery" 2>/dev/null)
case $? in
0)
echo "$reading" > "$cache"
mkdir -p "${log%/*}" && echo "$(date -Is) $reading" >> "$log"
;;
1) rm -f "$cache" ;; # receiver unplugged
esac
fi
if [ -s "$cache" ]; then
reading=$(cat "$cache")
case $reading in
100%*status=1*) display_text+="🖱️ ⚡100%  " ;;
*status=1*)
mv=${reading% mV}
display_text+="🖱️ ⚡~$(charging_percent "${mv##* }")  "
;;
*) display_text+="🖱️ ${reading%%%*}%  " ;;
esac
fi
fi

# Headset on a USB dongle, likewise (~/.config/headset-battery). The dongle
# answers for it, so ask every time; prints nothing while the headset is off.
headset_battery="$HOME/.local/bin/headset-battery"
if [ -x "$headset_battery" ]; then
reading=$(timeout 3 "$headset_battery" 2>/dev/null) && display_text+="🎧 $reading  "
fi

echo "$display_text" | xargs
