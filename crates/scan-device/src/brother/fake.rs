//! A made-up Brother scanner on this machine's loopback, for tests.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// The width the made-up scanner answers, in pixels at any resolution.
pub const WIDTH: u32 = 160;

/// What it does after a scan is started.
#[derive(Clone)]
pub struct Script {
    pub greeting: &'static [u8],
    /// What it says to the question of what it offers, when not the usual.
    pub answer: Option<Vec<u8>>,
    /// Sent once a scan is started, in pieces of `piece` bytes.
    pub scan: Vec<u8>,
    pub piece: usize,
    /// Then the connection is closed; else it stays open and silent.
    pub close: bool,
}

impl Default for Script {
    fn default() -> Script {
        Script {
            greeting: b"+OK 200\r\n",
            answer: None,
            scan: vec![0xc2],
            piece: 1000,
            close: false,
        }
    }
}

pub struct Fake {
    pub host: String,
    heard: Arc<Mutex<Vec<u8>>>,
    reset: Arc<AtomicBool>,
}

/// A block of a page's picture data.
pub fn data(page: u8, bytes: &[u8]) -> Vec<u8> {
    let mut block = vec![0x64, 7, 0, page, 0, 0, 0, 0, 0, 0];
    block.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    block.extend_from_slice(bytes);
    block
}

/// The block that says a page is complete.
pub fn done(page: u8) -> Vec<u8> {
    vec![0x82, 7, 0, page, 0, 0, 0, 0, 0, 0]
}

/// A made-up page of one gray, `width` by `height`, stating `stated` rows in its header as the
/// scanner states the height asked for.
pub fn page(width: u16, height: u16, stated: u16, shade: u8) -> Vec<u8> {
    let pixels: Vec<u8> = (0..usize::from(width) * usize::from(height))
        .flat_map(|i| [shade.wrapping_add((i % 3) as u8); 3])
        .collect();
    let mut jpeg = Vec::new();
    let encoded = jpeg_encoder::Encoder::new(&mut jpeg, 90).encode(
        &pixels,
        width,
        height,
        jpeg_encoder::ColorType::Rgb,
    );
    assert!(encoded.is_ok());
    if let Some(at) = jpeg.windows(2).position(|w| w == [0xff, 0xc0]) {
        jpeg[at + 5..at + 7].copy_from_slice(&stated.to_be_bytes());
    }
    jpeg
}

fn serve(mut stream: TcpStream, script: &Script, heard: &Mutex<Vec<u8>>, reset: &AtomicBool) {
    let _ = stream.write_all(script.greeting);
    let mut request = Vec::new();
    let mut byte = [0];
    while stream.read(&mut byte).is_ok_and(|n| n == 1) {
        if let Ok(mut heard) = heard.lock() {
            heard.push(byte[0]);
        }
        request.push(byte[0]);
        if byte[0] != 0x80 {
            continue;
        }
        if request.starts_with(b"\x1bI") {
            let text = format!("300,300,1,215,{WIDTH},0,0,\0");
            let mut answer = vec![0, text.len() as u8, 0];
            answer.extend_from_slice(text.as_bytes());
            let _ = stream.write_all(script.answer.as_ref().unwrap_or(&answer));
        } else if request.starts_with(b"\x1bX") {
            for piece in script.scan.chunks(script.piece.max(1)) {
                if let Err(error) = stream.write_all(piece) {
                    if error.kind() == ErrorKind::ConnectionReset {
                        reset.store(true, Ordering::SeqCst);
                    }
                    break;
                }
                thread::sleep(Duration::from_micros(200));
            }
            if script.close {
                return;
            }
        }
        request.clear();
    }
}

impl Fake {
    /// Serves one connection after another until the test ends.
    pub fn start(script: Script) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let host = listener.local_addr().expect("its address").to_string();
        let heard = Arc::new(Mutex::new(Vec::new()));
        let kept = heard.clone();
        let reset = Arc::new(AtomicBool::new(false));
        let broken = reset.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &script, &kept, &broken);
            }
        });
        Fake { host, heard, reset }
    }

    /// Whether a connection was broken off while it was still sending.
    pub fn was_reset(&self) -> bool {
        self.reset.load(Ordering::SeqCst)
    }

    /// All it has been sent.
    pub fn heard(&self) -> Vec<u8> {
        self.heard.lock().map(|h| h.clone()).unwrap_or_default()
    }

    /// Whether it was told to stop, waiting a moment for that to arrive.
    pub fn told_to_stop(&self) -> bool {
        (0..200).any(|_| {
            let told = self.heard().ends_with(super::wire::RESET);
            if !told {
                thread::sleep(Duration::from_millis(10));
            }
            told
        })
    }
}
