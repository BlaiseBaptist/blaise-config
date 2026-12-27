# mouse-battery

Prints the battery of the CompX 2.4G wireless mouse (receiver `3554:f5d5`),
which the kernel and UPower don't report. `waybar/scripts/bluetooth-devices.sh`
shows it in the bluetooth pill on any box where the tool is installed.

Install on the box the receiver is plugged into:

```sh
cd ~/.config/mouse-battery
cargo build --release
install -Dm755 target/release/mouse-battery ~/.local/bin/mouse-battery
sudo install -m644 70-mouse-battery.rules /etc/udev/rules.d/
sudo udevadm control --reload
```

Then replug the receiver so the rule applies.

`mouse-battery [seconds]` waits that long for a sleeping mouse to wake (default
0). Exit codes: 0 read, 1 no receiver or no access, 2 mouse asleep, off or on
its cable.
