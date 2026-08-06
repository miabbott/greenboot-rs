# Plan: Restrict greenboot to bootc/rpm-ostree systems

## Context / Problem

greenboot-rs currently assumes it is always running on a bootc- or
rpm-ostree-managed system. There is no hard gate: `main()` /
`health_check()` (src/main.rs) runs config loading, health-check scripts,
MOTD writes, grubenv reads/writes, reboot, and rollback unconditionally.
The only existing ostree/bootc awareness is `detect_os_deployment()`
(src/lib/handler.rs:14-53), which is consulted lazily for cosmetic MOTD
text and to pick which command (`bootc` vs `rpm-ostree`) to invoke during
rollback — it is not used as a precondition for the tool running at all.

Goal: if greenboot is installed on a system that is not bootc- or
rpm-ostree-based, it must take **no action whatsoever** — no script
execution, no filesystem writes, no grub/reboot/rollback, ideally the
binary should not even be invoked.

## Decisions already made (do not re-litigate without checking with user)

1. **Container-mode interaction**: The new gate applies **unconditionally**,
   including when `running_in_container()` is true (used for MicroShift-style
   deployments, added in commit `1fe996c`). This is a deliberate behavior
   change: containerized deployments that want greenboot to actually run
   its checks/MOTD logic must bind-mount `/run/ostree-booted` from the host
   into the container's mount namespace (e.g.
   `-v /run/ostree-booted:/run/ostree-booted:ro`). This must be called out
   explicitly in the README and changelog since it could silently break
   existing container deployments that don't bind-mount this file.
2. **Guard exit behavior**: When the binary-level guard trips, the process
   exits with code 0 and logs a single `info`-level message. This is NOT
   an error condition (matches systemd Condition semantics: "skip" is not
   "fail"). Do not use `bail!`/non-zero exit for this path.
3. **`Requires: rpm-ostree` in greenboot-rs.spec**: Out of scope for this
   change. Do not touch packaging Requires/dependencies as part of this
   work, even though it's a related latent issue (see "Related findings,
   not in scope" below).
4. Do not fix the `bootc`-binary-missing edge case in `detect_os_deployment()`
   (see "Related findings, not in scope" below) unless separately requested.

## Design

### Layer 1 — systemd unit `Condition` (primary gate; binary never runs)

Add `ConditionPathExists=/run/ostree-booted` to the `[Unit]` section of:

- `usr/lib/systemd/system/greenboot-healthcheck.service`
- `usr/lib/systemd/system/greenboot-set-rollback-trigger.service`

Rationale: `/run/ostree-booted` is created by ostree on every ostree-managed
boot (both plain rpm-ostree and bootc), and is already the canonical marker
used by `detect_os_deployment()`. When the condition is unmet, systemd skips
the unit's start job without treating it as a failure — the `greenboot`
binary is never exec'd, so nothing is read or written. Skipped units do not
break `RequiredBy=`/`Requires=` chains (`greenboot-healthcheck.service` is
`RequiredBy=boot-complete.target`), so boot is not blocked on non-ostree
systems.

`greenboot-success.target` needs no change — it has no `ExecStart`.

This project already uses this idiom (`ConditionNeedsUpdate=|/etc` /
`ConditionNeedsUpdate=|/var` in `greenboot-set-rollback-trigger.service`),
so this is consistent with existing style.

### Layer 2 — binary-level guard (defense-in-depth)

1. Refactor the inline check currently at the top of `detect_os_deployment()`
   (src/lib/handler.rs:15-18: `if !Path::new("/run/ostree-booted").exists() ...`)
   into a standalone, testable helper in `src/lib/handler.rs`:

   ```rust
   /// Path to the marker file created by ostree on every ostree-managed boot
   /// (both rpm-ostree and bootc deployments).
   const OSTREE_BOOTED_MARKER: &str = "/run/ostree-booted";

   /// Returns true if the given marker path exists, indicating an
   /// ostree-managed boot (bootc or rpm-ostree).
   fn is_ostree_based_system_at(marker_path: &str) -> bool {
       Path::new(marker_path).exists()
   }

   /// Returns true if this system was booted via ostree (bootc or
   /// rpm-ostree). This is the authoritative, cheap, dependency-free
   /// signal used to gate whether greenboot should run at all.
   pub fn is_ostree_based_system() -> bool {
       is_ostree_based_system_at(OSTREE_BOOTED_MARKER)
   }
   ```

   Update `detect_os_deployment()` to call `is_ostree_based_system()` (or
   the `_at` variant with the constant) instead of duplicating the
   `Path::new(...).exists()` check. Keep `detect_os_deployment()`'s
   existing behavior otherwise unchanged (it still shells out to
   `bootc status --booted --json` to distinguish bootc vs rpm-ostree for
   rollback purposes — that's a separate concern from the top-level gate).

   Export `is_ostree_based_system` from `src/lib/mod.rs` (already does
   `pub use handler::*;`, so no extra work needed there beyond making the
   function `pub`).

2. In `src/main.rs::main()`, add the gate immediately after CLI parsing and
   logger init, and **before** `GreenbootConfig::get_config()` or the
   `match cli.command { ... }` block:

   ```rust
   fn main() -> Result<()> {
       let cli = Cli::parse();
       pretty_env_logger::formatted_builder()
           .filter_level(cli.log_level.to_log())
           .init();

       if !is_ostree_based_system() {
           log::info!(
               "'/run/ostree-booted' not found; not a bootc or rpm-ostree system. Greenboot takes no action."
           );
           return Ok(());
       }

       match cli.command {
           Commands::HealthCheck => health_check(),
           Commands::SetRollbackTrigger => { ... } // unchanged
       }
   }
   ```

   This must apply to **both** `Commands::HealthCheck` and
   `Commands::SetRollbackTrigger`, and must run regardless of
   `running_in_container()` (per decision #1 above — do NOT special-case
   container mode here).

   Import: add `is_ostree_based_system` to the existing
   `use greenboot::detect_os_deployment;` import line (or fold into the
   larger `use greenboot::{...}` block) in src/main.rs.

### Test coverage

- Add `#[cfg(test)] mod tests` coverage in `src/lib/handler.rs` for
  `is_ostree_based_system_at()`, following the existing pattern in
  `src/lib/grub.rs` (uses injectable paths + tempfile/tempdir fixtures,
  see `test_boot_counter_set` etc. around src/lib/grub.rs:179+). Cover:
  - marker file present → `true`
  - marker file absent → `false`
- Optional (not required, flag as follow-up if not done): a lightweight
  tmt/integration test that runs the `greenboot` binary directly on a
  non-ostree image/container and asserts: exit code 0, no journal errors,
  no filesystem mutations (no grubenv writes, no `/etc/motd.d/boot-status`
  write). The existing `tmt/tests/test.sh` matrix (`bootc-qcow2`,
  `bootc-anaconda-iso`, `ostree-commit`, `fedora-iot-raw`) only exercises
  real ostree/bootc images today; there is no "plain RPM / non-ostree"
  test case in `tests/*.sh` or `tmt/tests/greenboot-test.fmf`.

### Documentation updates

- `README.md`: add an explicit statement that greenboot is a strict no-op
  (by design) on non-bootc/non-rpm-ostree systems, and document the new
  requirement for containerized deployments (MicroShift-style) to
  bind-mount `/run/ostree-booted` from the host if they want greenboot's
  checks/MOTD logic to execute inside the container.
- `greenboot-rs.spec` `%changelog`: add an entry describing the new
  restriction and the container bind-mount requirement, following the
  existing changelog entry style/format in that file.

## Suggested commit breakdown (clean history)

1. **Prep commit**: extract `is_ostree_based_system()` / `_at()` out of
   `detect_os_deployment()` in src/lib/handler.rs, add unit tests. No
   behavior change (detect_os_deployment's observable behavior is
   identical before/after).
2. **Feature commit**: add the binary-level guard in `src/main.rs::main()`.
3. **Feature commit**: add `ConditionPathExists=/run/ostree-booted` to
   `usr/lib/systemd/system/greenboot-healthcheck.service` and
   `usr/lib/systemd/system/greenboot-set-rollback-trigger.service`.
4. **Docs commit**: README note + spec changelog entry documenting the
   restriction and the container bind-mount requirement.

Each commit needs `Assisted-by: <model>` per repo/user conventions (see
top-level AGENTS.md) and no `Signed-off-by` line unless the human adds it.

## Files to touch

- `src/lib/handler.rs` — add `is_ostree_based_system`/`_at`, refactor
  `detect_os_deployment()`, add unit tests.
- `src/main.rs` — add the gate in `main()`, update imports.
- `usr/lib/systemd/system/greenboot-healthcheck.service` — add
  `ConditionPathExists=/run/ostree-booted`.
- `usr/lib/systemd/system/greenboot-set-rollback-trigger.service` — add
  `ConditionPathExists=/run/ostree-booted`.
- `README.md` — document the restriction + container bind-mount note.
- `greenboot-rs.spec` — changelog entry only (no version/Requires changes
  per decision #3).

## Verification checklist before calling this done

- [ ] `cargo build` / `cargo test` pass in the worktree.
- [ ] `cargo clippy` clean (repo appears to use standard rustfmt/clippy
      conventions — verify via any CI workflow files under `.github/` if
      present).
- [ ] New unit tests for `is_ostree_based_system_at()` pass and actually
      exercise both true/false branches.
- [ ] Manually inspect that `detect_os_deployment()`'s behavior is
      byte-for-byte unchanged after the refactor (same log messages, same
      return values) — this should be a pure extraction, not a rewrite.
- [ ] `systemd-analyze verify` (or equivalent) on the two modified `.service`
      files if tooling is available, to confirm the added `Condition=` line
      doesn't break unit parsing.
- [ ] Confirm `git diff` only touches the files listed above — no
      unrelated changes.
- [ ] Real test note: the tmt-based integration tests
      (`tmt/tests/test.sh`, `tests/greenboot-*.sh`) require privileged VM
      provisioning and cannot be run in this container — CI will need to
      validate on real bootc/ostree images. Flag this to the human if the
      full tmt suite can't be exercised locally.

## Related findings, not in scope for this change

- `detect_os_deployment()` returns `None` (misclassifying the system as
  "not ostree-based") whenever the `bootc` binary is missing from `$PATH`,
  even if `/run/ostree-booted` exists — i.e. a real rpm-ostree-only system
  without `bootc` installed would incorrectly be told "Rollback only
  supported in bootc or rpm-ostree environment." This is a pre-existing
  bug, decoupled from the new `is_ostree_based_system()` gate (which only
  checks the marker file), but worth a separate fix/ticket.
- `greenboot-rs.spec:39` has `Requires: rpm-ostree` on the base `greenboot`
  package — an install-time dependency, not a runtime check, and
  potentially incorrect for pure-bootc systems that don't ship
  `rpm-ostree`. Left untouched per user decision; worth a separate
  packaging discussion.
- `usr/lib/greenboot/check/required.d/02_watchdog.sh:62` unconditionally
  shells out to `rpm-ostree status --json` with no bootc-aware fallback.
  Not affected by this change (script only runs if the Rust binary gets
  past the new gate, which only happens on genuine ostree/bootc systems),
  but noted for completeness.
