//! Build/run dispatcher for the interchangeable GUI front ends.
//!
//! Cargo has no native syntax for a custom `--gui <name>` flag on `build`/
//! `run`, so this crate provides it: `cargo xtask <build|run|check> [--gui
//! egui|designer] [cargo args...] [-- <args passed to the emulator>]`
//! simply re-invokes `cargo <build|run|check> -p <package for that GUI> ...`.
//!
//! A `--release` build is one meant to be handed to someone, so it gets the two
//! things that make it a single file they can double-click: no console window
//! (the crates' `release` feature) and no dependency on the MSVC runtime
//! redistributable.
//!
//! `--gui` defaults to `egui`, matching the workspace's `default-members`
//! (`gui/egui`) so that plain `cargo build`/`cargo run` also default to the
//! egui front end.
//!
//! Registered as the `cargo xtask` alias in `.cargo/config.toml`.

use std::process::{Command, ExitCode};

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
}

fn print_usage() {
    eprintln!(
        "usage: cargo xtask <build|run> [--gui egui|designer] [cargo args...] [-- <emulator args>]"
    );
    eprintln!("       --gui defaults to `egui` when omitted");
    eprintln!("       --gui designer builds gui/designer (block design + hardware debugger)");
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(cargo_subcommand) = args.next() else {
        print_usage();
        return ExitCode::FAILURE;
    };
    if cargo_subcommand != "build" && cargo_subcommand != "run" && cargo_subcommand != "check" {
        print_usage();
        return ExitCode::FAILURE;
    }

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

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let mut cmd = Command::new(cargo);
    cmd.arg(&cargo_subcommand).arg("-p").arg(gui.package()).args(&cargo_args);
    let release = cargo_args.iter().any(|arg| arg == "--release" || arg == "-r");
    if release {
        cmd.arg("--features").arg("release");
        append_rustflag(&mut cmd, "-C target-feature=+crt-static");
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
