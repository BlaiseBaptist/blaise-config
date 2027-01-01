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

The output is `60% status=0 3937 mV`. `status=1` means charging, and then the
percentage is meaningless: it climbed from 60 to 95 in 90 seconds while the
voltage went from 4107 to 4139 mV, then sat at 95. The bar shows an estimate from
the voltage instead, such as `⚡~70%`, or `⚡~80%+` once the voltage levels off at
4200 mV. A reported 100 is shown as is, assuming the mouse only says so when
full; we haven't seen that yet. The bar also appends each reading to `~/.local/state/mouse-battery.log`.
