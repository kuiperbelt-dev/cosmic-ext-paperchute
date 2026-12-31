//! The made-up scanner as a program, to stand in for `scan-device` in window checks.
//! `FAKE_SCANNER` says what it does, as `Script::parse` reads it.

use scan_device::fake::{Script, serve};

fn main() -> std::io::Result<()> {
    let text = std::env::var("FAKE_SCANNER").unwrap_or_default();
    let script = Script::parse(&text).ok_or_else(|| std::io::Error::other("bad FAKE_SCANNER"))?;
    serve(std::io::stdin(), std::io::stdout(), script)
}
