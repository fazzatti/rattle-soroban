//! Give each compiler invocation an isolated directory for its outputs.
use std::{
    env, fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

pub(crate) const CLI: &str = env!("CARGO_BIN_EXE_rattle-soroban");

pub(crate) struct Case(pub(crate) PathBuf);

impl Case {
    pub(crate) fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let path = env::temp_dir().join(format!(
            "rattle-test-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    pub(crate) fn out(&self) -> PathBuf {
        self.0.join("out/test.wasm")
    }

    pub(crate) fn run(&self, command: &mut Command, expected_error: Option<&str>) -> String {
        let result = command.current_dir(&self.0).output().unwrap();
        let stdout = String::from_utf8(result.stdout).unwrap();
        let stderr = String::from_utf8(result.stderr).unwrap();
        if let Some(reason) = expected_error {
            assert!(!result.status.success(), "unexpected acceptance: {stdout}");
            assert!(
                stderr.contains(reason),
                "expected {reason}: {stdout}\n{stderr}"
            );
            assert!(!stdout.contains("All functions verified."));
            stderr
        } else {
            assert!(result.status.success(), "{stdout}\n{stderr}");
            assert!(stdout.contains("All functions verified."), "{stdout}");
            stdout
        }
    }

    pub(crate) fn build(
        &self,
        source: &str,
        flags: &[&str],
        expected_error: Option<&str>,
    ) -> String {
        fs::write(self.0.join("test.rt"), source).unwrap();
        self.run(
            Command::new(CLI).args(["build", "test.rt"]).args(flags),
            expected_error,
        )
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
