//! The helper where libsane is not what it should be. These run on any machine with a C
//! compiler.

use std::process::Command;

use scan_device::{Client, Color, Settings, Source, Update};

const HELPER: &str = env!("CARGO_BIN_EXE_scan-device");

/// Runs on any machine: a libsane of its own that prints as it starts, as some drivers do.
#[test]
fn what_a_driver_prints_stays_out_of_the_answers() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("stub.c");
    std::fs::write(
        &source,
        r#"#include <stdio.h>
#include <unistd.h>
static const void *none[1];
int sane_init(int *v, void *a) {
    printf("Created directory: /nowhere\n"); fflush(stdout);
    if (write(1, "more noise", 10) != 10) return 9;
    return 0;
}
void sane_exit(void) {}
int sane_get_devices(const void ***list, int local) { puts("searching"); *list = none; return 0; }
int sane_open() { return 4; }
void sane_close() {}
const void *sane_get_option_descriptor() { return 0; }
int sane_control_option() { return 4; }
int sane_get_parameters() { return 4; }
int sane_start() { return 4; }
int sane_read() { return 4; }
void sane_cancel() {}
"#,
    )
    .unwrap();
    let built = Command::new("cc")
        .args(["-shared", "-fPIC", "-o"])
        .arg(dir.path().join("libsane.so.1"))
        .arg(&source)
        .status()
        .unwrap();
    assert!(built.success());
    let mut command = Command::new(HELPER);
    command.env("LD_LIBRARY_PATH", dir.path());
    let log = dir.path().join("log");
    command.stderr(std::fs::File::create(&log).unwrap());
    let mut client = Client::spawn(command).unwrap();
    assert_eq!(client.list(), Ok(Vec::new()));
    assert_eq!(client.list(), Ok(Vec::new()));
    drop(client);
    // Nor in the log: a driver may print what it got from a device.
    let logged = std::fs::read_to_string(log).unwrap();
    for printed in ["Created directory", "more noise", "searching"] {
        assert!(!logged.contains(printed), "{logged}");
    }
}

/// Runs on any machine: a driver whose feeder says it is out of paper only once the next
/// sheet has been started.
#[test]
fn a_feeder_that_runs_out_after_a_sheet_was_started_ends_the_scan_well() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("stub.c");
    std::fs::write(
        &source,
        r#"#include <string.h>
static int sheet, sent;
struct parameters { int format, last, bytes, width, lines, depth; };
int sane_init(int *v, void *a) { return 0; }
void sane_exit(void) {}
int sane_get_devices() { return 4; }
int sane_open(const char *name, void **handle) { *handle = &sheet; return 0; }
void sane_close() {}
const void *sane_get_option_descriptor() { return 0; }
int sane_control_option() { return 4; }
int sane_get_parameters(void *h, struct parameters *p) {
    struct parameters all = {0, 1, 4, 4, -1, 8};
    *p = all;
    return 0;
}
int sane_start() { sheet++; sent = 0; return 0; }
int sane_read(void *h, unsigned char *into, int most, int *got) {
    *got = 0;
    if (sheet > 1) return 7;
    if (sent) return 5;
    memset(into, 0, 4);
    *got = 4;
    sent = 1;
    return 0;
}
void sane_cancel() {}
"#,
    )
    .unwrap();
    let built = Command::new("cc")
        .args(["-shared", "-fPIC", "-o"])
        .arg(dir.path().join("libsane.so.1"))
        .arg(&source)
        .status()
        .unwrap();
    assert!(built.success());
    let mut command = Command::new(HELPER);
    command.env("LD_LIBRARY_PATH", dir.path());
    let mut client = Client::spawn(command).unwrap();
    client.open("stub").unwrap();
    client
        .scan(&Settings {
            source: Source::Feeder,
            color: Color::Gray,
            ..Settings::default()
        })
        .unwrap();
    let mut pages = 0;
    loop {
        match client.update().unwrap() {
            Update::PageDone { .. } => pages += 1,
            Update::Done => break,
            _ => {}
        }
    }
    assert_eq!(pages, 1);
}
