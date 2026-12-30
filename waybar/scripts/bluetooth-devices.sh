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
mouse_battery="$HOME/.local/bin/mouse-battery"
if [ -x "$mouse_battery" ]; then
cache="${XDG_RUNTIME_DIR:-/tmp}/mouse-battery"
if [ -z "$(find "$cache" -mmin -5 2>/dev/null)" ]; then
reading=$(timeout 3 "$mouse_battery" 2>/dev/null)
case $? in
0) echo "${reading%%%*}" > "$cache" ;;
1) rm -f "$cache" ;; # receiver unplugged
esac
fi
[ -s "$cache" ] && display_text+="🖱️ $(cat "$cache")%  "
fi

# Headset on a USB dongle, likewise (~/.config/headset-battery). The dongle
# answers for it, so ask every time; prints nothing while the headset is off.
headset_battery="$HOME/.local/bin/headset-battery"
if [ -x "$headset_battery" ]; then
reading=$(timeout 3 "$headset_battery" 2>/dev/null) && display_text+="🎧 $reading  "
fi

echo "$display_text" | xargs
