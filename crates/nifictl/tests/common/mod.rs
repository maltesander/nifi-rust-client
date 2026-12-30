//! Helpers shared by the tests that run the `nifictl` binary.

use std::path::Path;
use std::process::Command;

/// A `nifictl` command isolated from the developer's machine.
///
/// `HOME` points at a directory that does not exist, so the real
/// `~/.nifictl` is never read or written, and every environment variable
/// that influences `nifictl` is cleared.
pub fn nifictl() -> Command {
    nifictl_in(&Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-such-home"))
}

/// Same as [`nifictl`], with `HOME` set to `home`.
pub fn nifictl_in(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_nifictl"));
    cmd.env("HOME", home);
    for var in [
        "NIFI_URL",
        "NIFI_USERNAME",
        "NIFI_PASSWORD",
        "NIFI_TOKEN",
        "NIFICTL_CONFIG",
        "NIFICTL_ALLOW_PLAINTEXT_SECRETS",
        "RUST_LOG",
    ] {
        cmd.env_remove(var);
    }
    cmd
}
