//! D-307: the managed local slskd configuration file. Only `soulseek.username` and
//! `soulseek.password` change; everything else survives; the file is replaced atomically with a
//! rolling 0600 backup, never through a symlink, a hard link or over a concurrent edit.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use aether_library::slskd_config::{FileError, ManagedFile, Password, PasswordChange, Username};
use serde_json::{Value, json};

const KEY: &str = "aether-integration-key-0123456789";

fn fixture() -> Value {
    json!({
        "debug": false,
        "remote_configuration": false,
        "flags": { "no_connect": true, "no_share_scan": true, "no_version_check": true },
        "directories": { "downloads": "/downloads", "incomplete": "/incomplete" },
        "shares": { "directories": [] },
        "web": { "authentication": {
            "username": "web-admin", "password": "web-secret",
            "api_keys": { "aether": { "key": KEY, "role": "administrator", "cidr": "0.0.0.0/0" } }
        } },
        "soulseek": { "address": "vps.slsknet.org", "port": 2271, "listen_port": 50300,
            "description": "unknown sibling", "username": "old-user", "password": "old-pass" },
        "future_option": { "nested": [1, 2, { "deep": null }], "big": 18446744073709551615u64 }
    })
}

struct Dir {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    file: PathBuf,
}

fn setup(doc: &Value) -> Dir {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("app");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let file = dir.join("slskd.yml");
    write_raw(&file, serde_json::to_vec_pretty(doc).unwrap().as_slice());
    Dir {
        _tmp: tmp,
        dir,
        file,
    }
}

fn write_raw(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn user(name: &str) -> Username {
    Username::parse(name).unwrap()
}

fn set(pw: &str) -> PasswordChange {
    PasswordChange::Set(Password::parse(pw).unwrap())
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Read → patch → prepare → publish, the way the route does it.
fn save(path: &Path, name: &str, pw: PasswordChange) -> Result<bool, FileError> {
    let file = ManagedFile::open(path)?;
    let loaded = file.read()?;
    loaded.safety()?;
    let Some(bytes) = loaded.patch(&user(name), &pw)? else {
        return Ok(false);
    };
    let published = file.prepare(&loaded, bytes)?.publish()?;
    assert!(published.durable);
    Ok(true)
}

#[test]
fn only_the_account_changes_and_the_old_file_becomes_the_backup() {
    let d = setup(&fixture());
    let original = fs::read(&d.file).unwrap();
    let inode = fs::metadata(&d.file).unwrap().ino();
    assert!(save(&d.file, "new-user", set("new-pass")).unwrap());

    let written: Value = serde_json::from_slice(&fs::read(&d.file).unwrap()).unwrap();
    let mut want = fixture();
    want["soulseek"]["username"] = json!("new-user");
    want["soulseek"]["password"] = json!("new-pass");
    assert_eq!(written, want);
    let meta = fs::metadata(&d.file).unwrap();
    assert_eq!(meta.mode() & 0o7777, 0o600);
    assert_ne!(
        meta.ino(),
        inode,
        "replaced by rename, not rewritten in place"
    );
    assert_eq!(meta.nlink(), 1);

    let backup = d.dir.join("slskd.yml.aether-prev");
    assert_eq!(fs::read(&backup).unwrap(), original);
    assert_eq!(fs::metadata(&backup).unwrap().mode() & 0o7777, 0o600);
    assert_eq!(entries(&d.dir), ["slskd.yml", "slskd.yml.aether-prev"]);

    // The next save rolls the backup: it holds the previous credentials, one copy only.
    let second = fs::read(&d.file).unwrap();
    assert!(save(&d.file, "new-user", set("third-pass")).unwrap());
    assert_eq!(fs::read(&backup).unwrap(), second);
    assert_eq!(entries(&d.dir), ["slskd.yml", "slskd.yml.aether-prev"]);
}

#[test]
fn a_missing_soulseek_object_is_created() {
    let mut doc = fixture();
    doc.as_object_mut().unwrap().remove("soulseek");
    let d = setup(&doc);
    assert!(save(&d.file, "me", set("pw")).unwrap());
    let written: Value = serde_json::from_slice(&fs::read(&d.file).unwrap()).unwrap();
    assert_eq!(
        written["soulseek"],
        json!({ "username": "me", "password": "pw" })
    );
    assert_eq!(written["web"], fixture()["web"]);
}

#[test]
fn values_the_yaml_reader_could_reinterpret_round_trip_exactly() {
    for (name, pw) in [
        ("yes", "null"),
        ("~", "a\"b\\c: #d"),
        ("zażółć", "pass word ünï 🎵"),
        ("null", "yes"),
        ("- x", "{ [ & * ! | > ' % @ `"),
    ] {
        let d = setup(&fixture());
        assert!(save(&d.file, name, set(pw)).unwrap(), "{name}");
        let written: Value = serde_json::from_slice(&fs::read(&d.file).unwrap()).unwrap();
        assert_eq!(written["soulseek"]["username"], json!(name));
        assert_eq!(written["soulseek"]["password"], json!(pw));
        let loaded = ManagedFile::open(&d.file).unwrap().read().unwrap();
        let account = loaded.account();
        assert_eq!(account.username.as_deref(), Some(name));
        assert!(account.has_password);
    }
}

#[test]
fn an_unchanged_account_writes_nothing() {
    let d = setup(&fixture());
    let before = fs::metadata(&d.file).unwrap();
    assert!(!save(&d.file, "old-user", PasswordChange::Keep).unwrap());
    assert!(!save(&d.file, "old-user", set("old-pass")).unwrap());
    let after = fs::metadata(&d.file).unwrap();
    assert_eq!(
        (before.ino(), before.mtime_nsec()),
        (after.ino(), after.mtime_nsec())
    );
    assert_eq!(entries(&d.dir), ["slskd.yml"]);
}

#[test]
fn keeping_the_password_needs_the_same_username_and_a_stored_password() {
    let d = setup(&fixture());
    let loaded = ManagedFile::open(&d.file).unwrap().read().unwrap();
    // A new username without a fresh password would send the old password for another account.
    assert!(matches!(
        loaded.patch(&user("other-user"), &PasswordChange::Keep),
        Err(FileError::PasswordRequired)
    ));
    let mut doc = fixture();
    doc["soulseek"]["password"] = json!("");
    let d = setup(&doc);
    let loaded = ManagedFile::open(&d.file).unwrap().read().unwrap();
    assert!(!loaded.account().has_password);
    assert!(matches!(
        loaded.patch(&user("old-user"), &PasswordChange::Keep),
        Err(FileError::PasswordRequired)
    ));
}

#[test]
fn the_binding_key_must_be_one_of_the_files_own_api_keys() {
    let d = setup(&fixture());
    let loaded = ManagedFile::open(&d.file).unwrap().read().unwrap();
    assert!(loaded.holds_api_key(KEY));
    assert!(!loaded.holds_api_key("another-key-0123456789"));
    assert!(!loaded.holds_api_key(""));
    let mut doc = fixture();
    doc["web"]["authentication"]
        .as_object_mut()
        .unwrap()
        .remove("api_keys");
    doc["web"]["authentication"]["api_key"] = json!("primary-key-0123456789");
    let d = setup(&doc);
    let loaded = ManagedFile::open(&d.file).unwrap().read().unwrap();
    assert!(loaded.holds_api_key("primary-key-0123456789"));
    assert!(!loaded.holds_api_key(KEY));
}

#[test]
fn debug_and_a_disabled_config_watch_are_refused() {
    for (patch, want) in [
        (json!({"debug": true}), "debug"),
        (json!({"debug": "True"}), "debug"),
        (json!({"debug": 1}), "debug"),
        (json!({"Debug": false, "debug": false}), "format"),
        (json!({"flags": {"no_config_watch": true}}), "watch"),
        (json!({"flags": {"no_config_watch": "true"}}), "watch"),
        (json!({"flags": {"NoConfigWatch": false}}), "format"),
    ] {
        let mut doc = fixture();
        for (k, v) in patch.as_object().unwrap() {
            if k == "flags" {
                for (fk, fv) in v.as_object().unwrap() {
                    doc["flags"][fk] = fv.clone();
                }
            } else {
                doc[k] = v.clone();
            }
        }
        let d = setup(&doc);
        let got = ManagedFile::open(&d.file)
            .unwrap()
            .read()
            .and_then(|l| l.safety());
        match (want, got) {
            ("debug", Err(FileError::DebugOn))
            | ("watch", Err(FileError::ConfigWatchOff))
            | ("format", Err(FileError::Format)) => {}
            (want, got) => panic!("{patch}: want {want}, got {got:?}"),
        }
    }
    for ok in [json!(false), json!("false"), json!("False")] {
        let mut doc = fixture();
        doc["debug"] = ok.clone();
        doc["flags"]["no_config_watch"] = ok;
        let d = setup(&doc);
        ManagedFile::open(&d.file)
            .unwrap()
            .read()
            .unwrap()
            .safety()
            .unwrap();
    }
}

#[test]
fn only_an_explicit_no_connect_true_is_accepted() {
    // slskd connects by itself at start unless `flags.no_connect` is on; a save must never leave
    // a file that logs in with the new account after the next restart.
    let mut cases = Vec::new();
    let mut missing = fixture();
    missing["flags"]
        .as_object_mut()
        .unwrap()
        .remove("no_connect");
    cases.push(missing);
    let mut no_flags = fixture();
    no_flags.as_object_mut().unwrap().remove("flags");
    cases.push(no_flags);
    for v in [
        json!(false),
        json!(null),
        json!("false"),
        json!(1),
        json!("yes"),
    ] {
        let mut doc = fixture();
        doc["flags"]["no_connect"] = v;
        cases.push(doc);
    }
    for doc in cases {
        let d = setup(&doc);
        let got = ManagedFile::open(&d.file)
            .unwrap()
            .read()
            .and_then(|l| l.safety());
        assert!(matches!(got, Err(FileError::AutoConnect)), "{doc}: {got:?}");
        let before = fs::read(&d.file).unwrap();
        assert!(matches!(
            save(&d.file, "new-user", set("new-pass")),
            Err(FileError::AutoConnect)
        ));
        assert_eq!(fs::read(&d.file).unwrap(), before);
        assert_eq!(entries(&d.dir), ["slskd.yml"]);
    }
    // Another spelling of the flag is ambiguous, not a substitute.
    let mut doc = fixture();
    doc["flags"]["NoConnect"] = json!(true);
    let d = setup(&doc);
    let got = ManagedFile::open(&d.file)
        .unwrap()
        .read()
        .and_then(|l| l.safety());
    assert!(matches!(got, Err(FileError::Format)), "{got:?}");
    let d = setup(&fixture());
    ManagedFile::open(&d.file)
        .unwrap()
        .read()
        .unwrap()
        .safety()
        .unwrap();
}

#[test]
fn files_outside_aethers_json_form_are_refused_unchanged() {
    let cases: Vec<Vec<u8>> = vec![
        b"soulseek:\n  username: me\n".to_vec(),
        b"{\"soulseek\": {} } # comment".to_vec(),
        b"// c\n{}".to_vec(),
        b"[]".to_vec(),
        b"{\"soulseek\": []}".to_vec(),
        b"{\"soulseek\": {\"username\": 5}}".to_vec(),
        b"{\"Soulseek\": {}}".to_vec(),
        b"{\"soulseek\": {\"UserName\": \"x\"}}".to_vec(),
        b"{\"soulseek\": {\"user_name\": \"x\"}}".to_vec(),
        b"{\"soulseek\": {\"username\": \"a\", \"username\": \"b\"}}".to_vec(),
        b"{\"a\": 1, \"a\": 2}".to_vec(),
        b"{\"rate\": 1.5}".to_vec(),
        b"{\"big\": 1e400}".to_vec(),
        b"\xEF\xBB\xBF{}".to_vec(),
        b"{\"s\": \"\xff\"}".to_vec(),
    ];
    for bytes in cases {
        let d = setup(&json!({}));
        write_raw(&d.file, &bytes);
        let got = ManagedFile::open(&d.file)
            .and_then(|f| f.read())
            .and_then(|l| l.patch(&user("me"), &set("pw")).map(|_| ()));
        assert!(
            matches!(got, Err(FileError::Format)),
            "{:?}: {got:?}",
            String::from_utf8_lossy(&bytes)
        );
        assert_eq!(fs::read(&d.file).unwrap(), bytes);
    }
}

#[test]
fn a_symlinked_file_or_folder_is_never_followed() {
    let d = setup(&fixture());
    let real = d.dir.join("real.yml");
    fs::rename(&d.file, &real).unwrap();
    symlink(&real, &d.file).unwrap();
    let got = ManagedFile::open(&d.file).and_then(|f| f.read());
    assert!(matches!(got, Err(FileError::Path)), "{got:?}");

    let d = setup(&fixture());
    let link = d.dir.parent().unwrap().join("linked");
    symlink(&d.dir, &link).unwrap();
    let got = ManagedFile::open(&link.join("slskd.yml"));
    assert!(matches!(got, Err(FileError::Path)), "{:?}", got.err());
}

#[test]
fn hard_links_fifos_loose_modes_and_huge_files_are_refused() {
    let d = setup(&fixture());
    fs::hard_link(&d.file, d.dir.join("other")).unwrap();
    let got = ManagedFile::open(&d.file).unwrap().read();
    assert!(
        matches!(got, Err(FileError::Unsafe)),
        "nlink: {:?}",
        got.err()
    );

    let d = setup(&fixture());
    fs::remove_file(&d.file).unwrap();
    let c = std::ffi::CString::new(d.file.to_str().unwrap()).unwrap();
    // SAFETY: valid NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let got = ManagedFile::open(&d.file).unwrap().read();
    assert!(
        matches!(got, Err(FileError::Unsafe)),
        "fifo: {:?}",
        got.err()
    );

    let d = setup(&fixture());
    fs::set_permissions(&d.file, fs::Permissions::from_mode(0o640)).unwrap();
    let got = ManagedFile::open(&d.file).unwrap().read();
    assert!(
        matches!(got, Err(FileError::Unsafe)),
        "mode: {:?}",
        got.err()
    );

    let d = setup(&fixture());
    fs::set_permissions(&d.dir, fs::Permissions::from_mode(0o770)).unwrap();
    let got = ManagedFile::open(&d.file);
    assert!(
        matches!(got, Err(FileError::Unsafe)),
        "dir mode: {:?}",
        got.err()
    );

    let d = setup(&fixture());
    let mut huge = b"{\"pad\": \"".to_vec();
    huge.resize(1024 * 1024 + 16, b'a');
    huge.extend_from_slice(b"\"}");
    write_raw(&d.file, &huge);
    let got = ManagedFile::open(&d.file).unwrap().read();
    assert!(
        matches!(got, Err(FileError::Unsafe)),
        "size: {:?}",
        got.err()
    );

    let d = setup(&fixture());
    let got = ManagedFile::open(&d.dir.join("missing.yml"))
        .unwrap()
        .read();
    assert!(
        matches!(got, Err(FileError::Path)),
        "missing: {:?}",
        got.err()
    );
    assert!(matches!(
        ManagedFile::open(Path::new("relative.yml")),
        Err(FileError::Path)
    ));
}

#[test]
fn an_edit_between_read_and_rename_is_a_conflict_that_keeps_the_edit() {
    for replace in [false, true] {
        let d = setup(&fixture());
        let file = ManagedFile::open(&d.file).unwrap();
        let loaded = file.read().unwrap();
        let bytes = loaded.patch(&user("new"), &set("pw")).unwrap().unwrap();
        let prepared = file.prepare(&loaded, bytes).unwrap();
        // Someone edits the file meanwhile: in place, or by replacing it.
        let mut edited = fixture();
        edited["shares"]["directories"] = json!(["/music"]);
        let edit = serde_json::to_vec_pretty(&edited).unwrap();
        if replace {
            let other = d.dir.join("edit.tmp");
            write_raw(&other, &edit);
            fs::rename(&other, &d.file).unwrap();
        } else {
            fs::write(&d.file, &edit).unwrap();
        }
        let got = prepared.publish();
        assert!(matches!(got, Err(FileError::Conflict)), "{:?}", got.err());
        assert_eq!(
            fs::read(&d.file).unwrap(),
            edit,
            "the concurrent edit survives"
        );
        assert_eq!(
            entries(&d.dir),
            ["slskd.yml", "slskd.yml.aether-prev"],
            "no temporary file is left"
        );
    }
}

#[test]
fn a_prepared_write_that_is_dropped_leaves_the_file_and_no_temporary() {
    let d = setup(&fixture());
    let original = fs::read(&d.file).unwrap();
    let file = ManagedFile::open(&d.file).unwrap();
    let loaded = file.read().unwrap();
    let bytes = loaded.patch(&user("new"), &set("pw")).unwrap().unwrap();
    drop(file.prepare(&loaded, bytes).unwrap());
    assert_eq!(fs::read(&d.file).unwrap(), original);
    assert_eq!(entries(&d.dir), ["slskd.yml", "slskd.yml.aether-prev"]);
}

#[test]
fn a_foreign_backup_name_is_never_clobbered() {
    let d = setup(&fixture());
    let target = d.dir.join("elsewhere");
    write_raw(&target, b"precious");
    symlink(&target, d.dir.join("slskd.yml.aether-prev")).unwrap();
    let got = save(&d.file, "new", set("pw"));
    assert!(matches!(got, Err(FileError::ForeignBackup)), "{got:?}");
    assert_eq!(fs::read(&target).unwrap(), b"precious");

    for mode in [0o644, 0o400] {
        let d = setup(&fixture());
        let backup = d.dir.join("slskd.yml.aether-prev");
        fs::write(&backup, b"foreign").unwrap();
        fs::set_permissions(&backup, fs::Permissions::from_mode(mode)).unwrap();
        let original = fs::read(&d.file).unwrap();
        let got = save(&d.file, "new", set("pw"));
        assert!(
            matches!(got, Err(FileError::ForeignBackup)),
            "{mode:o}: {got:?}"
        );
        assert_eq!(fs::read(&backup).unwrap(), b"foreign");
        assert_eq!(fs::read(&d.file).unwrap(), original);
        assert_eq!(entries(&d.dir), ["slskd.yml", "slskd.yml.aether-prev"]);
    }

    let d = setup(&fixture());
    fs::create_dir(d.dir.join("slskd.yml.aether-prev")).unwrap();
    assert!(matches!(
        save(&d.file, "new", set("pw")),
        Err(FileError::ForeignBackup)
    ));
}

#[test]
fn input_bounds_and_secret_formatting() {
    for bad in [
        "",
        " lead",
        "trail ",
        "a\nb",
        "tab\t",
        "\u{7f}x",
        &"u".repeat(65),
    ] {
        assert!(Username::parse(bad).is_err(), "{bad:?}");
    }
    assert!(Username::parse(&"ż".repeat(32)).is_ok(), "64 bytes");
    assert!(
        Username::parse(&format!("{}a", "ż".repeat(32))).is_err(),
        "65 bytes"
    );
    for bad in ["", "a\nb", "\u{0}", &"p".repeat(257)] {
        assert!(Password::parse(bad).is_err(), "{bad:?}");
    }
    assert!(Password::parse(" spaces kept ").is_ok());
    assert!(Password::parse(&"p".repeat(256)).is_ok());
    let canary = "canary-pass-4711";
    let change = PasswordChange::Set(Password::parse(canary).unwrap());
    let shown = format!("{change:?} {:?}", Password::parse(canary).unwrap());
    assert!(!shown.contains(canary), "{shown}");
    assert!(shown.contains("Set"), "{shown}");
}
