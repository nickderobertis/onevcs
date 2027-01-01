//! An already published `onevcs`, run beside this build over one scratch state root.
//!
//! The binary is the one inside the `onevcs-cli` wheel on PyPI, which needs no credential,
//! held to the digest PyPI published for it. It is fetched once per checkout, into
//! `target/released-onevcs/`, and a host that cannot fetch it fails the journey: one that
//! skipped would say nothing about the release other processes here are running.

use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

/// One platform's published wheel: where PyPI serves it, and its SHA-256.
struct Wheel {
    path: &'static str,
    sha256: &'static str,
}

/// The oldest release driving work on the hosts this build is installed on.
pub const OLDEST_RUNNING: &str = "0.78.1";

fn wheel() -> Wheel {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Wheel {
            path: "8f/9d/9ab2dbfeca30b9e6a8f242d09a4aad219773de55f513d4ae476f26658264/onevcs_cli-0.78.1-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.whl",
            sha256: "8b3c1a895e94e9ba03bfdfd3b7f5e6ca0cc35cb5a0219935ea31ed0f960026a4",
        },
        ("linux", "aarch64") => Wheel {
            path: "74/25/8e4d370821a554a0fb07248fed4752966ffc6a47e5e008b55e963f410551/onevcs_cli-0.78.1-py3-none-manylinux_2_17_aarch64.manylinux2014_aarch64.whl",
            sha256: "e77234dd41847a0d1debb03626c27b9374d39b764ad58e63418b1a5603624777",
        },
        ("macos", "aarch64") => Wheel {
            path: "70/19/8c060f4dddab8211743b52e476b389b955ee2752f5379dbb5cc3230ded45/onevcs_cli-0.78.1-py3-none-macosx_11_0_arm64.whl",
            sha256: "9de75916a55a5954660ae57132069d49a21a7562e8ff7ca2bb150fe41d06cca6",
        },
        (os, arch) => panic!("onevcs {OLDEST_RUNNING} published no wheel for {os} on {arch}"),
    }
}

/// The published [`OLDEST_RUNNING`] binary.
pub fn oldest_running() -> PathBuf {
    let wheel = wheel();
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/released-onevcs")
        .join(format!("{OLDEST_RUNNING}-{}", &wheel.sha256[..12]));
    let binary = directory.join("onevcs");
    if binary.exists() {
        return binary;
    }
    std::fs::create_dir_all(&directory).expect("a directory for the released binary");
    let url = format!("https://files.pythonhosted.org/packages/{}", wheel.path);
    let fetched = Command::new("curl")
        .args(["-fsSL", "--retry", "3", "--max-time", "120", &url])
        .output()
        .expect("curl runs");
    assert!(
        fetched.status.success(),
        "onevcs {OLDEST_RUNNING} could not be fetched from PyPI ({url}): {}\nnext: restore \
         access to files.pythonhosted.org and run this journey again",
        String::from_utf8_lossy(&fetched.stderr)
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&fetched.stdout)),
        wheel.sha256,
        "{url} is not the wheel PyPI published"
    );
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(fetched.stdout)).expect("a wheel is a zip");
    let held = format!("onevcs_cli-{OLDEST_RUNNING}.data/scripts/onevcs");
    let mut contents = Vec::new();
    archive
        .by_name(&held)
        .unwrap_or_else(|e| panic!("the wheel holds no {held}: {e}"))
        .read_to_end(&mut contents)
        .expect("the binary reads");
    // Moved into place whole, so a journey running beside this one finds all of it or none.
    let staged = directory.join(format!("onevcs.{}", std::process::id()));
    std::fs::write(&staged, contents).expect("the released binary is written");
    std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
        .expect("the released binary is executable");
    std::fs::rename(&staged, &binary).expect("the released binary is in place");
    binary
}
