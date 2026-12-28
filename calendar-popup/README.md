# calendar-popup

Calendar that opens under the waybar clock when it is clicked. Click the clock
again, click outside it or press Escape to close it.

Change month with the arrows at the top, by scrolling over it, or with
Left/Right (Up/Down for years). "Today" or Home goes back to today.

Install on each box (needs `gtk4` and `gtk4-layer-shell`):

```sh
cd ~/.config/calendar-popup
cargo build --release
install -Dm755 target/release/calendar-popup ~/.local/bin/calendar-popup
```
