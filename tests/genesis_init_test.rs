//! testaruda#111: `init` must append to `.genesis/tools.toml`, never
//! replace existing tool entries — and a rerun must stay idempotent.
//!
//! The genesis manifest is shared registry space: a fixture config with a
//! foreign `[tools.other]` and a `[tools.wai]` entry must survive init
//! byte-for-byte apart from the appended testaruda entry.

use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

/// Panic-with-context helper (same pattern as genesis_compatibility.rs).
trait Require: Sized {
    type Ok;
    fn require(self, msg: &str) -> Self::Ok;
}
impl<T, E: std::fmt::Debug> Require for Result<T, E> {
    type Ok = T;
    fn require(self, msg: &str) -> T {
        self.unwrap_or_else(|e| panic!("{msg}: {e:?}"))
    }
}

const FIXTURE_MANIFEST: &str = "\
[tools.other]
description = \"A foreign tool that must survive init\"

[tools.other.detector]
type = \"directory\"
path = \".other\"

[tools.wai]
description = \"Workflow manager for AI-assisted development\"

[tools.wai.detector]
type = \"directory\"
path = \".wai\"
";

/// Seed a minimal project with a pre-existing genesis manifest.
fn seeded_project() -> TempDir {
    let dir = tempfile::tempdir().require("tempdir");
    fs::create_dir_all(dir.path().join(".genesis")).require("mkdir .genesis");
    fs::write(dir.path().join(".genesis/tools.toml"), FIXTURE_MANIFEST).require("write manifest");
    let _ = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .output()
        .require("git init");
    dir
}

fn run_init(dir: &Path) {
    let out = Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .arg("init")
        .current_dir(dir)
        .output()
        .require("run testaruda init");
    assert!(
        out.status.success(),
        "init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn manifest_of(dir: &Path) -> String {
    fs::read_to_string(dir.join(".genesis/tools.toml")).require("read manifest")
}

#[test]
fn init_appends_without_removing_existing_entries() {
    let dir = seeded_project();
    run_init(dir.path());

    let manifest = manifest_of(dir.path());
    assert!(
        manifest.contains("[tools.wai]"),
        "wai entry must survive init:\n{manifest}"
    );
    assert!(
        manifest.contains("[tools.other]"),
        "foreign entry must survive init:\n{manifest}"
    );
    assert!(
        manifest.contains("[tools.testaruda]"),
        "testaruda must be appended:\n{manifest}"
    );
    assert!(
        manifest.contains("path = \".wai\""),
        "wai detector must be untouched:\n{manifest}"
    );
}

#[test]
fn init_rerun_is_idempotent() {
    let dir = seeded_project();
    run_init(dir.path());
    let once = manifest_of(dir.path());
    run_init(dir.path());
    let twice = manifest_of(dir.path());

    let count = twice.matches("[tools.testaruda]").count();
    assert_eq!(count, 1, "rerun must not duplicate the testaruda entry");
    assert_eq!(
        once.matches("[tools.wai]").count(),
        twice.matches("[tools.wai]").count(),
        "rerun must not drop existing entries"
    );
}

#[test]
fn init_refuses_to_clobber_an_unparseable_manifest() {
    // testaruda#111's failure class: register regenerates the manifest from
    // an empty default when the existing file cannot be parsed, silently
    // dropping every entry. Init must refuse instead.
    let dir = seeded_project();
    fs::write(
        dir.path().join(".genesis/tools.toml"),
        "[tools.wai]\ndescription = \"kept\"\n\n[tools.wai.detector]\ntype = \"directory\"\npath = 42\n",
    )
    .require("write malformed manifest");
    let before = fs::read_to_string(dir.path().join(".genesis/tools.toml")).require("read");

    let out = Command::new(env!("CARGO_BIN_EXE_testaruda"))
        .arg("init")
        .current_dir(dir.path())
        .output()
        .require("run testaruda init");
    assert!(
        !out.status.success(),
        "init must fail closed on an unparseable manifest"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("malformed"),
        "the error must name the problem: {stderr}"
    );
    let after = fs::read_to_string(dir.path().join(".genesis/tools.toml")).require("read after");
    assert_eq!(before, after, "the manifest must be left untouched");
}
