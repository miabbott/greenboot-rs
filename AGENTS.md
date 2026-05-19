# greenboot-rs Agent Guide

## Overview

greenboot-rs is a Rust rewrite of greenboot, a health-check framework for bootc/rpm-ostree based systems. It validates system health after boot and automatically rolls back to the previous deployment if health checks fail.

The binary is installed as `/usr/libexec/greenboot/greenboot` with two subcommands:
- `health-check` - runs health check scripts and manages boot status
- `set-rollback-trigger` - marks deployment for rollback on next boot

## Project Structure

**Core source:**
- `src/main.rs` - binary entry point with CLI and subcommand handling
- `src/lib/mod.rs` - library root
- `src/lib/greenboot.rs` - health check script discovery and execution
- `src/lib/grub.rs` - GRUB environment variable manipulation
- `src/lib/handler.rs` - OS deployment detection, reboot, rollback, MOTD
- `src/lib/mount.rs` - /boot filesystem remounting logic

**System integration:**
- `usr/lib/systemd/system/` - systemd service units and targets
- `usr/lib/greenboot/check/required.d/` - bundled required health checks
- `usr/lib/greenboot/check/wanted.d/` - bundled optional health checks
- `etc/greenboot/greenboot.conf` - configuration file
- `grub2/08_greenboot.cfg` - GRUB configuration snippet

**Build artifacts:**
- `greenboot-rs.spec` - RPM spec file producing `greenboot` and `greenboot-default-health-checks` packages
- `Cargo.toml` - Rust package manifest
- `Makefile` - build orchestration

## Building and Testing

**Build:**
```bash
cargo build              # Debug build
make build              # Same as cargo build
RELEASE=1 make build    # Release build
```

**Unit tests:**
```bash
cargo test              # Run unit tests
make check              # Same as cargo test
```

Note: Unit tests require root privileges because they write to `/usr/lib/greenboot` and `/etc/greenboot` during test setup. Run with `sudo` if needed.

**Test coverage:**
```bash
make test-coverage
```
Generates coverage report in `tests/coverage/html/index.html`. Requires `llvm-cov`, `llvm-profdata`, and `cargo-llvm-cov`.

**Integration tests:**
```bash
QUAY_USERNAME=<user> QUAY_PASSWORD=<pass> make integration-test
```
Requirements:
- Fedora Rawhide (43/44) OR CentOS Stream 10
- Quay.io credentials for pushing test container images

**Formatting and linting:**
```bash
cargo fmt                        # Auto-format code
make fmt                         # Same as cargo fmt
cargo clippy -- -D warnings -D clippy::panic -D clippy::todo  # Lint
```

## Conventions and Standards

**Code style:**
- Use `rustfmt` for formatting (enforced in CI)
- Run `clippy` with `-D warnings -D clippy::panic -D clippy::todo` before submitting
- All Rust source files must include SPDX header: `// SPDX-License-Identifier: BSD-3-Clause`

**Licensing:**
- BSD-3-Clause license (see LICENSE file)

**Commit messages:**
- Use conventional commit format
- Write in imperative mood
- Focus commit body on "why", not "what" (the diff shows what changed)

**Packaging:**
- RPM packaging for Fedora and RHEL
- Two packages produced:
  - `greenboot` - core framework and binary
  - `greenboot-default-health-checks` - curated health checks in `/usr/lib/greenboot/check/`

## Health Check Directories

User-provided scripts go in `/etc/greenboot/`:
- `check/required.d/` - scripts that MUST NOT FAIL (boot marked red if any fail)
- `check/wanted.d/` - scripts that MAY FAIL (warnings only, boot still green)
- `green.d/` - scripts to run after successful boot
- `red.d/` - scripts to run after failed boot

System-provided scripts ship in `/usr/lib/greenboot/check/` (read-only on ostree systems) via the `greenboot-default-health-checks` subpackage.

## Configuration

Environment variables can be set in `/etc/greenboot/greenboot.conf`:
- `GREENBOOT_MAX_BOOT_ATTEMPTS` - max boot attempts before rollback (default: 3)
- `GREENBOOT_WATCHDOG_CHECK_ENABLED` - enable/disable watchdog check (default: true)
- `GREENBOOT_WATCHDOG_GRACE_PERIOD` - hours after upgrade to consider watchdog reboot suspicious (default: 24)

## How It Works

1. `greenboot-healthcheck.service` runs before `boot-complete.target`
2. Executes `/usr/libexec/greenboot/greenboot health-check`
3. Runs scripts in `required.d/` and `wanted.d/`
4. If any required check fails:
   - Runs scripts in `red.d/`
   - Creates failure MOTD
   - Sets boot counter on first failure (GRUB decrements it on subsequent boots)
   - Reboots if attempts remain; triggers rollback if counter exhausted and rollback trigger is set
5. If all required checks pass:
   - Reaches `boot-complete.target`
   - Unsets `boot_counter` and sets `boot_success=1` in GRUB
   - Runs scripts in `green.d/`
   - Creates success MOTD
