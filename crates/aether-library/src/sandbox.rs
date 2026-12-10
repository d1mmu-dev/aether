//! ffmpeg runs confined (security review TM-002): it parses untrusted files (Soulseek downloads,
//! anything in the library), so a decoder exploit must not reach the hub's secrets, other files
//! or the network. The `aether` binary re-executes itself as `aether sandbox-exec`: that fresh,
//! single-threaded process restricts itself with Landlock, then `exec`s ffmpeg, so no `unsafe`
//! code runs between `fork` and `exec`.
//!
//! The confined process may read the system's programs and libraries, its input files and, for
//! a transcode, write into one directory; nothing else (not `/proc` of the hub, not `/data`, not
//! the music outside its input) and no TCP. On a kernel without Landlock it runs unconfined, as
//! before (best effort); tests run unconfined too, as no launcher is set.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use landlock::{
    ABI, Access, AccessFs, AccessNet, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus,
    Scope, path_beneath_rules,
};

/// The subcommand of the `aether` binary that confines, then runs a program.
pub const SUBCOMMAND: &str = "sandbox-exec";

static LAUNCHER: OnceLock<PathBuf> = OnceLock::new();

/// Turns confinement on: `launcher` is the `aether` binary (`std::env::current_exe`). Returns
/// how far this kernel confines (`FullyEnforced`, `PartiallyEnforced`, `NotEnforced`).
pub fn enable(launcher: PathBuf) -> String {
    let status = Command::new(&launcher)
        .args([SUBCOMMAND, "--check"])
        .env_clear()
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_else(|error| error.to_string());
    let _ = LAUNCHER.set(launcher);
    status
}

/// A command for `program` that may read `inputs` and write into `write_dir`, confined when
/// [`enable`]d. The caller adds the program's own arguments.
pub fn command(program: impl AsRef<Path>, inputs: &[&Path], write_dir: Option<&Path>) -> Command {
    let Some(launcher) = LAUNCHER.get() else {
        return Command::new(program.as_ref());
    };
    let mut cmd = Command::new(launcher);
    cmd.arg(SUBCOMMAND);
    for input in inputs {
        cmd.arg("--read").arg(input);
    }
    if let Some(dir) = write_dir {
        cmd.arg("--write").arg(dir);
    }
    cmd.arg("--").arg(program.as_ref());
    cmd
}

/// What `sandbox-exec` was asked to do.
#[derive(Debug, PartialEq)]
struct Request {
    read: Vec<PathBuf>,
    write: Option<PathBuf>,
    program: Vec<OsString>,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Option<Request> {
    let mut args = args.into_iter();
    let mut read = Vec::new();
    let mut write = None;
    loop {
        let arg = args.next()?;
        match arg.to_str() {
            Some("--read") => read.push(PathBuf::from(args.next()?)),
            Some("--write") => write = Some(PathBuf::from(args.next()?)),
            Some("--") => break,
            _ => return None,
        }
    }
    let program: Vec<OsString> = args.collect();
    (!program.is_empty()).then_some(Request {
        read,
        write,
        program,
    })
}

/// System locations every program needs (code, libraries, ld.so cache, devices like `/dev/null`).
const SYSTEM: &[&str] = &[
    "/usr",
    "/lib",
    "/lib64",
    "/bin",
    "/etc",
    "/dev",
    "/sys/devices/system/cpu",
];

fn confine(request: &Request) -> Result<RulesetStatus, landlock::RulesetError> {
    let abi = ABI::V6;
    let read = AccessFs::from_read(abi);
    let mut ruleset = Ruleset::default()
        .handle_access(AccessFs::from_all(abi))?
        .handle_access(AccessNet::from_all(abi))?
        .scope(Scope::from_all(abi))?
        .create()?
        .add_rules(path_beneath_rules(SYSTEM, read))?
        // This process's own `/proc` entry (the same after `exec`), never the hub's.
        .add_rules(path_beneath_rules(
            [format!("/proc/{}", std::process::id())],
            read,
        ))?
        .add_rules(path_beneath_rules(&request.read, read))?;
    ruleset = ruleset.add_rules(path_beneath_rules(
        ["/dev/null"],
        AccessFs::ReadFile | AccessFs::WriteFile,
    ))?;
    if let Some(dir) = &request.write {
        ruleset = ruleset.add_rules(path_beneath_rules([dir], read | AccessFs::from_write(abi)))?;
    }
    Ok(ruleset.restrict_self()?.ruleset)
}

/// `aether sandbox-exec [--read PATH]… [--write DIR] -- PROGRAM ARGS…`: confines this process,
/// then becomes `PROGRAM`. Returns only on failure, with the exit code to use.
pub fn exec_main(args: impl IntoIterator<Item = OsString>) -> i32 {
    use std::os::unix::process::CommandExt;
    let args: Vec<OsString> = args.into_iter().collect();
    if args.len() == 1 && args[0] == "--check" {
        // `aether sandbox-exec --check`: how far this kernel confines, for the startup log.
        let empty = Request {
            read: Vec::new(),
            write: None,
            program: Vec::new(),
        };
        return match confine(&empty) {
            Ok(status) => {
                println!("{status:?}");
                0
            }
            Err(error) => {
                println!("{error}");
                1
            }
        };
    }
    let Some(request) = parse(args) else {
        eprintln!("usage: aether {SUBCOMMAND} [--read PATH]... [--write DIR] -- PROGRAM ARGS...");
        return 2;
    };
    if let Err(error) = confine(&request) {
        eprintln!("aether {SUBCOMMAND}: cannot confine: {error}");
        return 126;
    }
    let error = Command::new(&request.program[0])
        .args(&request.program[1..])
        .exec();
    eprintln!("aether {SUBCOMMAND}: {error}");
    127
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn requests_parse_strictly() {
        assert_eq!(
            parse(os(&[
                "--read",
                "/m/a.flac",
                "--write",
                "/c",
                "--",
                "ffmpeg",
                "-i"
            ])),
            Some(Request {
                read: vec!["/m/a.flac".into()],
                write: Some("/c".into()),
                program: os(&["ffmpeg", "-i"]),
            })
        );
        for bad in [
            &["ffmpeg"][..],
            &["--read"],
            &["--", ""][..1],
            &["--bogus", "--", "x"],
        ] {
            assert_eq!(parse(os(bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn without_a_launcher_the_program_runs_directly() {
        let cmd = command("ffmpeg", &[Path::new("/m/a.flac")], None);
        assert_eq!(cmd.get_program(), "ffmpeg");
        assert_eq!(cmd.get_args().count(), 0);
    }
}
