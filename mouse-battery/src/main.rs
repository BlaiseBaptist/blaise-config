//! Reads the battery of a CompX (3554:f5d5) wireless mouse over hidraw.
use std::{fs, io::{Read, Write}, os::unix::fs::OpenOptionsExt, process::exit, thread::sleep, time::{Duration, Instant}};

const O_NONBLOCK: i32 = 0o4000;

fn checksum(b: &[u8]) -> u8 {
    b.iter().fold(0x55u8, |a, x| a.wrapping_sub(*x))
}

/// The receiver's hidraw node whose descriptor declares vendor report 8.
fn find() -> Option<String> {
    for e in fs::read_dir("/sys/class/hidraw").ok()?.flatten() {
        let dev = e.path().join("device");
        let id = fs::read_to_string(dev.join("uevent")).unwrap_or_default();
        let desc = fs::read(dev.join("report_descriptor")).unwrap_or_default();
        if id.contains("00003554:0000F5D5") && desc.windows(5).any(|w| w == [0x06, 0x02, 0xff, 0x09, 0x02]) {
            return Some(format!("/dev/{}", e.file_name().to_string_lossy()));
        }
    }
    None
}

/// Sends one read-only command and returns its validated reply, if any.
fn ask(f: &mut fs::File, cmd: u8) -> std::io::Result<Option<[u8; 17]>> {
    let mut req = [0u8; 17];
    req[0] = 0x08;
    req[1] = cmd;
    req[16] = checksum(&req[..16]);
    f.write_all(&req)?;
    let end = Instant::now() + Duration::from_millis(400);
    while Instant::now() < end {
        let mut r = [0u8; 64];
        match f.read(&mut r) {
            Ok(17) if r[..3] == [8, cmd, 0] && r[16] == checksum(&r[..16]) => {
                return Ok(Some(r[..17].try_into().unwrap()));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => sleep(Duration::from_millis(3)),
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

/// Waits up to `wait` for the mouse to be linked (command 3, byte 6), then reads its battery.
fn query(path: &str, wait: Duration) -> std::io::Result<Option<[u8; 17]>> {
    let mut f = fs::OpenOptions::new().read(true).write(true).custom_flags(O_NONBLOCK).open(path)?;
    let start = Instant::now();
    loop {
        if ask(&mut f, 3)?.is_some_and(|r| r[6] == 1) {
            if let Some(r) = ask(&mut f, 4)?.filter(|r| r[6] <= 100) {
                return Ok(Some(r));
            }
        }
        if start.elapsed() >= wait {
            return Ok(None);
        }
        sleep(Duration::from_millis(200));
    }
}

fn main() {
    let Some(path) = find() else { eprintln!("receiver not found"); exit(1) };
    let wait = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    match query(&path, Duration::from_secs(wait)) {
        Ok(Some(r)) => {
            println!("{}% status={} {} mV", r[6], r[7], u16::from_be_bytes([r[8], r[9]]));
            eprintln!("raw: {r:02x?}");
        }
        Ok(None) => { eprintln!("mouse is asleep, off or on its cable"); exit(2) }
        Err(e) => { eprintln!("{path}: {e}"); exit(1) }
    }
}
