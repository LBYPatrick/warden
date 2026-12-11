//! Check the colors sent to a real terminal. A widget buffer cannot detect backend color suppression.
use std::{
    fs::File,
    io::{Read, Write},
    os::{fd::FromRawFd, unix::process::CommandExt},
    process::Command,
    sync::mpsc,
    time::{Duration, Instant},
};

#[test]
fn monochrome_terminal_keeps_settings_rule_and_handles_modified_digits() {
    let home = tempfile::tempdir().unwrap();
    let mut size = libc::winsize {
        ws_row: 28,
        ws_col: 100,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let (mut master, mut slave) = (-1, -1);
    // openpty initializes both descriptors on success. Each File owns its descriptor.
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &raw mut size,
            )
        },
        0
    );
    let mut master = unsafe { File::from_raw_fd(master) };
    let slave = unsafe { File::from_raw_fd(slave) };
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_warden"));
    cmd.args(["tui"])
        .env("HOME", home.path())
        .env("NO_COLOR", "1")
        .env("TERM", "xterm-256color")
        .env("LC_ALL", "C")
        .env("COLORFGBG", "15;0")
        .stdin(slave.try_clone().unwrap())
        .stdout(slave.try_clone().unwrap())
        .stderr(slave);
    // Give the process its own controlling terminal before it enables raw mode.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().unwrap();
    drop(cmd);
    let mut reader = master.try_clone().unwrap();
    let (send, recv) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let mut buf = [0; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || send.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let drain_until = |needle: &[u8]| {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut data = Vec::new();
        while let Ok(bytes) = recv.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            data.extend(bytes);
            if data.windows(needle.len()).any(|s| s == needle) {
                return Some(data);
            }
        }
        None
    };
    let initial = drain_until(b"WORKSPACE");
    while recv.recv_timeout(Duration::from_millis(75)).is_ok() {}
    // Send a terminal background reply and Ctrl+6 together, as a terminal emulator can do.
    master
        .write_all(b"\x1b]11;rgb:1212/1212/1212\x07\x1b[54;5u")
        .unwrap();
    let settings = drain_until(b"Reset All");
    let _ = child.kill();
    let _ = child.wait();
    worker.join().unwrap();
    assert!(initial.is_some(), "the dashboard did not start");
    let settings = String::from_utf8_lossy(settings.as_deref().expect("Ctrl+6 opens Settings"));
    let rule = settings
        .find("────")
        .expect("Settings has an option group heading");
    let preceding = &settings[..rule];
    let border = preceding
        .rfind("38;2;62;62;62")
        .expect("Settings emits Ashley's gray rule");
    assert!(
        !preceding[border + "38;2;62;62;62".len()..].contains("38;2;"),
        "another foreground covered the divider"
    );
}
