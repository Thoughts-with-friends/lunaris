//! Build/run dispatcher for the interchangeable GUI front ends.
//!
//! Cargo has no native syntax for a custom `--gui <name>` flag on `build`/
//! `run`, so this crate provides it: `cargo xtask <build|run|check> [--gui
//! egui|designer] [cargo args...] [-- <args passed to the emulator>]`
//! simply re-invokes `cargo <build|run|check> -p <package for that GUI> ...`.
//!
//! A `--release` build is one meant to be handed to someone (the release
//! profile's LTO is for tagged releases; everyday builds use the dev profile,
//! which is opt-level 3). It gets the things that make it a single file they
//! can double-click: no console window (the crates' `gui_subsystem` feature), on
//! Windows no dependency on the MSVC runtime redistributable, and for the
//! emulator melonDS's JIT (`jit`; it compiles to nothing off x86-64).
//!
//! `cargo install-bin <dir> [--gui ..] [--release] [cargo args...]` builds the
//! same way (with the distributed features whatever the profile) and puts the
//! program in `<dir>` with what it needs beside it: for the emulator, the
//! `locales/` it reads its translations from. Without `--release` it is the
//! dev profile, which is opt-level 3: full speed, minus LTO's build time. CI
//! packs what this installs.
//!
//! `--gui` defaults to `egui`, matching the workspace's `default-members`
//! (`gui/egui`) so that plain `cargo build`/`cargo run` also default to the
//! egui front end.
//!
//! Registered as the `cargo xtask` alias in `.cargo/config.toml`.

use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

#[derive(Clone, Copy)]
enum Gui {
    /// The emulator, `gui/egui`.
    Egui,
    /// The block-design debugger, `gui/designer`.
    Designer,
}

impl Gui {
    /// Workspace package implementing this GUI. See `Cargo.toml`
    /// `[workspace] members` (`gui/egui` = `lunaris`).
    const fn package(self) -> &'static str {
        match self {
            Self::Egui => "lunaris",
            Self::Designer => "designer",
        }
    }

    /// The features a distributed build of this GUI is made with: a
    /// `--release` build, and whatever `install-bin` installs.
    const fn dist_features(self) -> &'static str {
        match self {
            Self::Egui => "gui_subsystem,jit",
            Self::Designer => "gui_subsystem",
        }
    }
}

fn print_usage() {
    eprintln!(
        "usage: cargo xtask <build|run> [--gui egui|designer] [cargo args...] [-- <emulator args>]"
    );
    eprintln!("       cargo install-bin <dir> [--gui egui|designer] [--release] [cargo args...]");
    eprintln!("       --gui defaults to `egui` when omitted");
    eprintln!("       --gui designer builds gui/designer (block design + hardware debugger)");
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(cargo_subcommand) = args.next() else {
        print_usage();
        return ExitCode::FAILURE;
    };
    let install_dir = if cargo_subcommand == "install-bin" {
        match args.next() {
            Some(dir) if !dir.starts_with('-') => Some(PathBuf::from(dir)),
            _ => {
                print_usage();
                return ExitCode::FAILURE;
            }
        }
    } else if matches!(cargo_subcommand.as_str(), "build" | "run" | "check") {
        None
    } else {
        print_usage();
        return ExitCode::FAILURE;
    };

    let mut gui = Gui::Egui;
    let mut cargo_args: Vec<String> = Vec::new();
    let mut emulator_args: Vec<String> = Vec::new();

    let rest: Vec<String> = args.collect();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--gui" => {
                gui = match rest.get(i + 1).map(String::as_str) {
                    Some("egui") => Gui::Egui,
                    Some("designer") => Gui::Designer,
                    other => {
                        eprintln!("invalid --gui value: {other:?} (expected `egui` or `designer`)");
                        return ExitCode::FAILURE;
                    }
                };
                i += 2;
            }
            "--" => {
                emulator_args = rest[i + 1..].to_vec();
                break;
            }
            other => {
                cargo_args.push(other.to_owned());
                i += 1;
            }
        }
    }

    if let Some(dir) = install_dir {
        return install_bin(gui, &dir, &cargo_args);
    }

    let mut cmd = cargo(&cargo_subcommand, gui, &cargo_args);
    if is_release(&cargo_args) {
        cmd.arg("--features").arg(gui.dist_features());
    }
    if !emulator_args.is_empty() {
        cmd.arg("--").args(&emulator_args);
    }

    match cmd.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(_) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("failed to invoke cargo: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `cargo <subcommand> -p <gui> <args>`, plus the static CRT for a release
/// build.
fn cargo(subcommand: &str, gui: Gui, args: &[String]) -> Command {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let mut cmd = Command::new(cargo);
    cmd.arg(subcommand).arg("-p").arg(gui.package()).args(args);
    // Static CRT only for MSVC: on Linux it would mean a static glibc, which
    // cannot load the system's OpenGL driver.
    if is_release(args) && cfg!(windows) {
        append_rustflag(&mut cmd, "-C target-feature=+crt-static");
    }
    cmd
}

fn is_release(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--release" || arg == "-r")
}

/// Build `gui` with its distributed features and put it, and what it needs
/// beside it, in `dir`.
fn install_bin(gui: Gui, dir: &Path, args: &[String]) -> ExitCode {
    let mut cmd = cargo("build", gui, args);
    // Diagnostics still go to the terminal as usual; stdout carries the JSON
    // that says where the executable landed (which `--target` and
    // `CARGO_TARGET_DIR` would otherwise make a guess).
    cmd.arg("--features")
        .arg(gui.dist_features())
        .arg("--message-format=json-render-diagnostics")
        .stdout(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("failed to invoke cargo: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut exe = None;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            exe = executable_in(&line, gui.package()).or(exe);
        }
    }
    match child.wait() {
        Ok(status) if status.success() => {}
        Ok(_) => return ExitCode::FAILURE,
        Err(e) => {
            eprintln!("failed to wait for cargo: {e}");
            return ExitCode::FAILURE;
        }
    }
    let Some(exe) = exe else {
        eprintln!("cargo built no `{}` executable", gui.package());
        return ExitCode::FAILURE;
    };

    match install(gui, &exe, dir) {
        Ok(()) => {
            eprintln!("installed {} into {}", gui.package(), dir.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("failed to install into {}: {e}", dir.display());
            ExitCode::FAILURE
        }
    }
}

/// The executable of the binary `name`, if `line` (one of cargo's JSON
/// messages) announces it.
fn executable_in(line: &str, name: &str) -> Option<PathBuf> {
    let message: serde_json::Value = serde_json::from_str(line).ok()?;
    if message["reason"] != "compiler-artifact" || message["target"]["name"] != name {
        return None;
    }
    message["executable"].as_str().map(PathBuf::from)
}

/// Copy `exe` into `dir`, and for the emulator the workspace's `locales/`.
fn install(gui: Gui, exe: &Path, dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let file_name = exe.file_name().ok_or_else(|| std::io::Error::other("no file name"))?;
    std::fs::copy(exe, dir.join(file_name))?;
    if matches!(gui, Gui::Egui) {
        // English is built in; every other language is a file read from
        // `locales/` beside the executable.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .ok_or_else(|| std::io::Error::other("xtask has no workspace above it"))?;
        copy_dir(&root.join("locales"), &dir.join("locales"))?;
    }
    Ok(())
}

/// Copy the directory `from` into `to`, recursively, overwriting files.
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Add `flag` to `RUSTFLAGS` for this invocation, keeping whatever the caller
/// had set.
///
/// Note that any change to `RUSTFLAGS` invalidates cached builds of the whole
/// dependency tree, which is why this is only done for release builds rather
/// than for every one.
fn append_rustflag(cmd: &mut Command, flag: &str) {
    let existing = std::env::var("RUSTFLAGS").unwrap_or_default();
    let combined =
        if existing.trim().is_empty() { flag.to_owned() } else { format!("{existing} {flag}") };
    cmd.env("RUSTFLAGS", combined);
}
