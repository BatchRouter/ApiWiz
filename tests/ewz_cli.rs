//! A packaged command has a private filename. Users should see the public name.
use std::fs;
use std::path::Path;
use std::process::{self, Command};

#[test]
fn packaged_command_preserves_usage_version_and_errors() {
    let binary = Path::new(env!("CARGO_BIN_EXE_awz"));
    let folder = binary
        .parent()
        .unwrap()
        .join(format!("EWZ test {}", process::id()));
    fs::create_dir(&folder).unwrap();
    // Exercise Windows command names on Unix runners too.
    let suffixes: &[&str] = if cfg!(windows) {
        &[".exe"]
    } else {
        &["", ".exe"]
    };
    for suffix in suffixes {
        let public = folder.join(format!("awz{suffix}"));
        let companion = folder.join(format!("ewz-cli{suffix}"));
        fs::copy(binary, &public).unwrap();
        fs::copy(binary, &companion).unwrap();
        for flag in ["--help", "--version", "--ewz-test-unknown-flag"] {
            let direct = Command::new(&public).arg(flag).output().unwrap();
            assert_eq!(direct.status.success(), flag != "--ewz-test-unknown-flag");
            let bundled = Command::new(&companion).arg(flag).output().unwrap();
            assert_eq!(bundled, direct, "{flag}");
        }
        for subcommand in ["desktop", "gui"] {
            let help = Command::new(&companion)
                .args([subcommand, "--help"])
                .output()
                .unwrap();
            assert!(help.status.success());
            let expected = format!("Usage: awz{suffix} desktop");
            assert!(String::from_utf8_lossy(&help.stdout).contains(&expected));
        }
        fs::remove_file(public).unwrap();
        fs::remove_file(companion).unwrap();
    }
    fs::remove_dir(folder).unwrap();
}
