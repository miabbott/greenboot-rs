// SPDX-License-Identifier: BSD-3-Clause

//! Integration tests for the GREENBOOT_CHECK_TIMEOUT feature (#83).
//!
//! These drive the real `greenboot healthcheck` binary end to end against
//! /etc/greenboot, so they must run as root inside a container
//! (`systemd-detect-virt --container` must succeed): container mode makes
//! greenboot skip all boot-counter, GRUB and reboot handling. Outside that
//! environment the tests skip rather than risk touching a real system.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Serialize tests: they all rewrite /etc/greenboot.
static GLOBAL_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

const BIN: &str = env!("CARGO_BIN_EXE_greenboot");
const ETC_GREENBOOT: &str = "/etc/greenboot";
const CONF: &str = "/etc/greenboot/greenboot.conf";

fn lock() -> &'static Mutex<()> {
    GLOBAL_LOCK.get_or_init(|| Mutex::new(()))
}

/// Skip the test unless it is safe to run greenboot for real.
fn require_root_container() -> bool {
    let uid = Command::new("id")
        .arg("-u")
        .output()
        .expect("failed to run id");
    if String::from_utf8_lossy(&uid.stdout).trim() != "0" {
        eprintln!("skipping: not running as root");
        return false;
    }
    let container = Command::new("systemd-detect-virt")
        .arg("--container")
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !container {
        eprintln!("skipping: not running inside a container (greenboot would reboot)");
        return false;
    }
    true
}

/// Restores /etc/greenboot on drop.
struct GreenbootEnv {
    conf_backup: Option<String>,
    created_conf: bool,
    created_dirs: Vec<String>,
}

impl GreenbootEnv {
    fn setup(timeout_secs: u64) -> Self {
        let backup = if Path::new(CONF).exists() {
            Some(fs::read_to_string(CONF).expect("read existing greenboot.conf"))
        } else {
            None
        };
        let created_conf = backup.is_none();

        fs::create_dir_all(format!("{ETC_GREENBOOT}/check/required.d")).unwrap();
        fs::create_dir_all(format!("{ETC_GREENBOOT}/check/wanted.d")).unwrap();

        let timeout_line = if timeout_secs > 0 {
            format!("GREENBOOT_CHECK_TIMEOUT={timeout_secs}\n")
        } else {
            String::new()
        };
        fs::write(
            CONF,
            format!("# test-generated config\nGREENBOOT_MAX_BOOT_ATTEMPTS=1\n{timeout_line}"),
        )
        .unwrap();

        // Start from a clean slate so unrelated system checks don't interfere.
        for dir in ["check/required.d", "check/wanted.d"] {
            let path = format!("{ETC_GREENBOOT}/{dir}");
            for entry in fs::read_dir(&path).unwrap().flatten() {
                let p = entry.path();
                if p.is_file() {
                    fs::remove_file(&p).unwrap();
                }
            }
        }

        GreenbootEnv {
            conf_backup: backup,
            created_conf,
            created_dirs: vec![],
        }
    }

    fn write_required(&mut self, name: &str, body: &str, executable: bool) {
        let path = format!("{ETC_GREENBOOT}/check/required.d/{name}");
        fs::write(&path, body).unwrap();
        if executable {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        self.created_dirs.push(path);
    }
}

impl Drop for GreenbootEnv {
    fn drop(&mut self) {
        for path in self.created_dirs.drain(..) {
            let _ = fs::remove_file(path);
        }
        match self.conf_backup.take() {
            Some(contents) => {
                fs::write(CONF, contents).unwrap();
            }
            None => {
                if self.created_conf {
                    let _ = fs::remove_file(CONF);
                }
            }
        }
    }
}

/// Run `greenboot healthcheck`, returning (exit status text, stdout+stderr, elapsed).
fn run_healthcheck() -> (Option<i32>, String, Duration) {
    let start = Instant::now();
    let output = Command::new(BIN)
        .args(["health-check"])
        .output()
        .expect("failed to run greenboot binary");
    let elapsed = start.elapsed();
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code(), combined, elapsed)
}

/// Compile kgiusti's signal-masking hanging check from issue #83.
/// Falls back to a bash script that ignores SIGTERM if no C compiler exists.
fn write_hanging_check(env: &mut GreenbootEnv) {
    let c_src = r#"
#include <stdio.h>
#include <stdlib.h>
#include <errno.h>
#include <signal.h>
#include <sys/select.h>
int main(void) {
    sigset_t mask;
    struct timespec timeout = {.tv_sec = 3600};
    if (sigfillset(&mask) != 0) abort();
    fprintf(stdout, "Sleeping for 3600 seconds...");
    fflush(stdout);
    pselect(0, 0, 0, 0, &timeout, &mask);
    return 0;
}
"#;
    let src_path = "/tmp/greenboot-test-hang.c";
    let bin_path = format!("{ETC_GREENBOOT}/check/required.d/01_signal_masking_hang");
    fs::write(src_path, c_src).unwrap();
    let compiled = Command::new("cc")
        .args(["-o", &bin_path, src_path])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let _ = fs::remove_file(src_path);
    if compiled {
        env.created_dirs.push(bin_path);
    } else {
        eprintln!("no C compiler available; using SIGTERM-ignoring bash script");
        env.write_required(
            "01_signal_masking_hang.sh",
            "#!/bin/bash\ntrap -- '' TERM INT\n echo Sleeping...\nsleep 3600\n",
            true,
        );
    }
}

/// A hanging required check must be killed at GREENBOOT_CHECK_TIMEOUT and
/// reported as a failed healthcheck (issue #83 repro, incl. signal masking).
#[test]
fn healthcheck_times_out_hanging_required_check() {
    let _guard = lock().lock().unwrap();
    if !require_root_container() {
        return;
    }
    let mut env = GreenbootEnv::setup(5);
    write_hanging_check(&mut env);

    let (code, output, elapsed) = run_healthcheck();

    assert_ne!(code, Some(0), "healthcheck must fail when a check times out");
    assert!(
        output.contains("timed out"),
        "output must report the timeout, got: {output}"
    );
    assert!(
        elapsed < Duration::from_secs(60),
        "healthcheck must not hang until the script's own 3600s sleep ends, took {elapsed:?}"
    );
}

/// The timeout must also kill grandchildren spawned by the check, since the
/// whole process group is signaled.
#[test]
fn healthcheck_timeout_kills_check_grandchildren() {
    let _guard = lock().lock().unwrap();
    if !require_root_container() {
        return;
    }
    let mut env = GreenbootEnv::setup(5);
    // Spawn a background sleep (grandchild) and then hang in the foreground.
    env.write_required(
        "01_spawns_grandchild.sh",
        "#!/bin/bash\nsleep 987654 &\ntrap -- '' TERM INT\necho hanging\nsleep 3600\n",
        true,
    );

    let (code, output, elapsed) = run_healthcheck();

    assert_ne!(code, Some(0));
    assert!(output.contains("timed out"), "got: {output}");
    assert!(elapsed < Duration::from_secs(60));

    // Give the kernel a moment to finish reaping, then verify the grandchild
    // (identifiable by its unique duration) is gone.
    std::thread::sleep(Duration::from_secs(1));
    let leftover = Command::new("pgrep")
        .args(["-f", "sleep 987654"])
        .output()
        .expect("pgrep");
    assert!(
        leftover.stdout.is_empty(),
        "grandchild survived the process-group kill: {:?}",
        String::from_utf8_lossy(&leftover.stdout)
    );
}

/// With the timeout unset (0), greenboot keeps waiting for the check to exit
/// on its own (previous behavior).
#[test]
fn healthcheck_without_timeout_waits_for_check() {
    let _guard = lock().lock().unwrap();
    if !require_root_container() {
        return;
    }
    let mut env = GreenbootEnv::setup(0);
    env.write_required(
        "01_slow_failing.sh",
        "#!/bin/bash\nsleep 3\nexit 1\n",
        true,
    );

    let (code, _output, elapsed) = run_healthcheck();

    assert_ne!(code, Some(0), "failing check must fail the healthcheck");
    assert!(
        elapsed >= Duration::from_secs(3),
        "without a timeout greenboot must wait for the check, returned in {elapsed:?}"
    );
}

/// A passing check under a configured timeout must still succeed.
#[test]
fn healthcheck_passes_with_timeout_set() {
    let _guard = lock().lock().unwrap();
    if !require_root_container() {
        return;
    }
    let mut env = GreenbootEnv::setup(10);
    env.write_required(
        "01_passing.sh",
        "#!/bin/bash\necho all good\nexit 0\n",
        true,
    );

    let (code, output, _elapsed) = run_healthcheck();

    assert_eq!(code, Some(0), "passing check must pass, output: {output}");
}
