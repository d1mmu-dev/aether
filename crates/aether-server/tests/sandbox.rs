//! `aether sandbox-exec` (security review TM-002): the confined program reads only what it was
//! given, writes only into its directory and cannot see the hub's `/proc` entry.

use std::process::{Command, Output};

const AETHER: &str = env!("CARGO_BIN_EXE_aether");

fn confined(args: &[&str], program: &[&str]) -> Output {
    Command::new(AETHER)
        .arg("sandbox-exec")
        .args(args)
        .arg("--")
        .args(program)
        .output()
        .unwrap()
}

#[test]
fn ffmpeg_sees_only_its_own_files() {
    let check = Command::new(AETHER)
        .args(["sandbox-exec", "--check"])
        .output()
        .unwrap();
    let status = String::from_utf8(check.stdout).unwrap();
    if status.trim() == "NotEnforced" {
        eprintln!("skipped: no Landlock on this kernel");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let given = dir.path().join("given.flac");
    let other = dir.path().join("other.flac");
    std::fs::write(&given, "in").unwrap();
    std::fs::write(&other, "secret").unwrap();
    let out_dir = dir.path().join("out");
    std::fs::create_dir(&out_dir).unwrap();
    let (given, other) = (given.to_str().unwrap(), other.to_str().unwrap());
    let write = out_dir.to_str().unwrap();

    let read = confined(&["--read", given], &["cat", given]);
    assert!(read.status.success(), "{read:?}");
    assert_eq!(read.stdout, b"in");
    assert!(
        !confined(&["--read", given], &["cat", other])
            .status
            .success()
    );
    let hub = format!("/proc/{}/environ", std::process::id());
    assert!(
        !confined(&["--read", given], &["cat", &hub])
            .status
            .success()
    );

    let script = format!(
        "echo x > {write}/a.mp3 && ! echo x > {}/b.mp3",
        dir.path().display()
    );
    let wrote = confined(&["--read", given, "--write", write], &["sh", "-c", &script]);
    assert!(wrote.status.success(), "{wrote:?}");
    assert!(!dir.path().join("b.mp3").exists());
}
