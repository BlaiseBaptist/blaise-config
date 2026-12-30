//! Reads the battery of a SteelSeries Arctis 1 Wireless (1038:12b3) headset over hidraw.
use std::{fs, io::{ErrorKind, Read, Write}, os::unix::fs::OpenOptionsExt, process::exit, thread::sleep, time::{Duration, Instant}};

const O_NONBLOCK: i32 = 0o4000;
/// Report 6, command 0x12: battery status.
const REQUEST: [u8; 2] = [0x06, 0x12];

/// The dongle's hidraw node whose descriptor declares vendor page 0xff43.
fn find() -> Option<String> {
    for e in fs::read_dir("/sys/class/hidraw").ok()?.flatten() {
        let dev = e.path().join("device");
        let id = fs::read_to_string(dev.join("uevent")).unwrap_or_default();
        let desc = fs::read(dev.join("report_descriptor")).unwrap_or_default();
        if id.contains("00001038:000012B3") && desc.windows(3).any(|w| w == [0x06, 0x43, 0xff]) {
            return Some(format!("/dev/{}", e.file_name().to_string_lossy()));
        }
    }
    None
}

/// The battery percentage, or None if the headset is off or doesn't answer.
fn query(path: &str) -> std::io::Result<Option<u8>> {
    let mut f = fs::OpenOptions::new().read(true).write(true).custom_flags(O_NONBLOCK).open(path)?;
    f.write_all(&REQUEST)?;
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end {
        let mut r = [0u8; 64];
        match f.read(&mut r) {
            Ok(n) if n >= 4 && r[..2] == REQUEST => {
                eprintln!("raw: {:02x?}", &r[..n]);
                // Byte 2 is 1 while the headset is off.
                return Ok((r[2] != 1).then_some(r[3].min(100)));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => sleep(Duration::from_millis(3)),
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

fn main() {
    let Some(path) = find() else { eprintln!("dongle not found"); exit(1) };
    match query(&path) {
        Ok(Some(level)) => println!("{level}%"),
        Ok(None) => { eprintln!("headset is off or not answering"); exit(2) }
        Err(e) => { eprintln!("{path}: {e}"); exit(1) }
    }
}
