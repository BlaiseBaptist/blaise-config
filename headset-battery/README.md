# headset-battery

Prints the battery of the SteelSeries Arctis 1 Wireless headset (dongle
`1038:12b3`), which the kernel and UPower don't report.
`waybar/scripts/bluetooth-devices.sh` shows it in the bluetooth pill, next to
the mouse, on any box where the tool is installed. The query is the one
[HeadsetControl](https://github.com/Sapd/HeadsetControl) uses.

Install on the box the dongle is plugged into:

```sh
cd ~/.config/headset-battery
cargo build --release
install -Dm755 target/release/headset-battery ~/.local/bin/headset-battery
sudo install -m644 70-headset-battery.rules /etc/udev/rules.d/
sudo udevadm control --reload
sudo udevadm trigger --settle --subsystem-match=hidraw
```

Exit codes: 0 read, 1 no dongle or no access, 2 headset off or not answering.
