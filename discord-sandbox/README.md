# discord-sandbox

Runs Discord in bubblewrap, and hides from it whether it has the focus.

Discord gets:

- `~/Downloads`, its own profile (`~/.config/discord`) and `~/.config/Vencord`.
  It can also read GTK's `settings.ini`, so its file picker follows the dark
  theme. The rest of the home directory doesn't exist for it.
- the network, the GPU for drawing, and the sound server (microphone included).
- notifications and a tray icon, if `xdg-dbus-proxy` is installed. Nothing else
  on D-Bus.
- web links opened in the browser. Other links are refused.

It gets no webcam, screen sharing, X11, other processes, or game detection, and
its push-to-talk and mute hotkeys only work in its own window.

## Focus

Discord talks to a filter (`src/wayland.rs`) instead of sway. Each window is
told it is focused once, and never told otherwise. Modifiers and the clipboard,
which sway sends along with the focus, wait for the next key press or click.
Protocols that list windows, report idleness or capture the screen are hidden.

What still shows:

- keys, clicks and the mouse moving over the window.
- sway stops asking for frames while the window is on a hidden workspace, so
  Discord could work out that it isn't visible.
- the sound server tells its clients which programs are playing or recording.
- the network is the host's, so services on localhost and the LAN are in reach.

## Install

```sh
sudo pacman -S --needed bubblewrap xdg-dbus-proxy
cd ~/.config/discord-sandbox
cargo build --release
install -Dm755 target/release/discord-sandbox ~/.local/bin/discord-sandbox
ln -sf discord-sandbox ~/.local/bin/discord
install -Dm644 discord.desktop ~/.local/share/applications/discord.desktop
```

The desktop entry replaces the packaged one, so menus and `discord://` links use
the sandbox. `/usr/bin/discord` itself still starts Discord without it.
