#!/bin/sh
# Live temperature target for the cpu-profile-limits fan controller.
set -eu

target_file=/run/cpu-profile-limits/fan_start_temp
package_temp_file=/run/cpu-profile-limits/pkg_temp
minimum=30
maximum=80
step=1

read_target() {
    value=
    if ! { IFS= read -r value < "$target_file"; } 2>/dev/null; then
        # Older tmpfiles configs seeded a bare 50. Waybar writes a newline.
        [ "$value" != 50 ] || return 1
    fi
    case "$value" in *[!0-9]*|'') return 1 ;; esac
    [ "$value" -ge "$minimum" ] || value=$minimum
    [ "$value" -le "$maximum" ] || value=$maximum
    printf '%s' "$value"
}

set_target() {
    value=$1
    [ "$value" -ge "$minimum" ] || value=$minimum
    [ "$value" -le "$maximum" ] || value=$maximum
    printf '%s\n' "$value" > "$target_file"
}

lock_target() {
    state_dir=${XDG_RUNTIME_DIR:?Waybar must set XDG_RUNTIME_DIR}/cpu-power-tuning
    mkdir -p "$state_dir"
    exec 9>"$state_dir/fan-target.lock"
    flock -x 9
}

case "${1:-show}" in
    up|down)
        # Waybar starts one process per scroll event.
        lock_target
        if ! current=$(read_target); then
            temperature=$(cat "$package_temp_file")
            case "$temperature" in *[!0-9]*|'') exit 1 ;; esac
            current=$(((temperature + 500) / 1000))
        fi
        if [ "$1" = up ]; then current=$((current + step)); else current=$((current - step)); fi
        set_target "$current"
        ;;
    set-default)
        lock_target
        : > "$target_file"
        ;;
    show)
        if current=$(read_target); then
            printf '{"text":"󰈐 %s°","tooltip":"Target temp: %s°C\\nClick to return to Auto"}\n' \
                "$current" "$current"
        else
            printf '{"text":"󰈐 --°","tooltip":"Auto fan control\\nScroll to set a target"}\n'
        fi
        ;;
    *) exit 2 ;;
esac
