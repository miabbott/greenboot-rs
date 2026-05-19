# greenboot-rs Architecture

This document describes the architecture of greenboot-rs with emphasis on external dependencies, hardcoded assumptions, and fragility points that could break under future changes.

## 1. System Overview

greenboot-rs is a health-check framework for bootc and rpm-ostree systems. It runs during boot to validate the system is healthy, and triggers automatic rollback if health checks fail after multiple reboot attempts.

The boot lifecycle works as follows:

1. System boots. GRUB's `08_greenboot.cfg` decrements `boot_counter` if set and `boot_success=0`
2. systemd starts `greenboot-set-rollback-trigger.service` early (if `/etc` or `/var` need updates)
3. systemd starts `greenboot-healthcheck.service` before `boot-complete.target`
4. greenboot-rs runs health check scripts from `/usr/lib/greenboot` and `/etc/greenboot`
5. On success: sets `boot_success=1`, unsets `boot_counter`, writes success MOTD
6. On failure: decrements `boot_counter`, reboots. If counter reaches 0 and rollback trigger is set, calls `bootc rollback` or `rpm-ostree rollback`

## 2. Component Architecture

### CLI Entry Point (`src/main.rs`)

Responsibilities:
- Parse CLI arguments (subcommands: `health-check`, `set-rollback-trigger`)
- Load config from `/etc/greenboot/greenboot.conf` using INI parser
- Orchestrate health check execution and handle outcomes
- Manage `/boot` mount state during GRUB variable operations via `with_boot_rw()`
- Detect container environments via `systemd-detect-virt --container`
- Check for previous rollback in journal via `journalctl -b -1 -u greenboot-healthcheck.service`

Data flow: CLI -> config -> health check -> GRUB var writes (with /boot remount) -> reboot/rollback

### Health Check Script Runner (`src/lib/greenboot.rs`)

Responsibilities:
- Discover health check scripts in `/usr/lib/greenboot` and `/etc/greenboot` via glob
- Filter by `.sh` extension OR executable bit
- Execute scripts: `.sh` files with `bash -C`, others directly
- Distinguish `required.d` (must pass) vs `wanted.d` (log warnings)
- Run `green.d` scripts on success, `red.d` on failure
- Support skipping scripts via `DISABLED_HEALTHCHECKS` config

### GRUB Variable Manager (`src/lib/grub.rs`)

Responsibilities:
- Read/write GRUB environment variables at `/boot/grub2/grubenv`
- Invoke `grub2-editenv /boot/grub2/grubenv list|set|unset`
- Parse `key=value` lines from stdout
- Manage `boot_counter`, `boot_success`, `greenboot_rollback_trigger`

### Deployment Handler (`src/lib/handler.rs`)

Responsibilities:
- Detect deployment manager: check `/run/ostree-booted`, then parse `bootc status --booted --json` to distinguish bootc vs rpm-ostree
- Trigger reboot via `systemctl reboot`
- Trigger rollback via `bootc rollback` or `rpm-ostree rollback`
- Write MOTD to `/etc/motd.d/boot-status`

### Boot Mount Manager (`src/lib/mount.rs`)

Responsibilities:
- Detect `/boot` mount state (ro/rw) by parsing `/proc/mounts`
- Remount `/boot` read-write: `mount -o remount,rw /boot`
- Remount `/boot` read-only: `mount -o remount,bind,ro /boot` (note the asymmetry)

### systemd Integration

- `greenboot-healthcheck.service`: `Type=oneshot`, runs `/usr/libexec/greenboot/greenboot health-check`, starts before `boot-complete.target`
- `greenboot-set-rollback-trigger.service`: runs early (before `sysinit.target`), triggers on `/etc` or `/var` updates via `ConditionNeedsUpdate`

### GRUB Boot Counter Logic (`grub2/08_greenboot.cfg`)

- If `boot_counter` is set and `boot_success=0`, decrements `boot_counter`
- If `boot_counter` reaches 0 or -1, sets `default=1` (boot second deployment, i.e., rollback)
- Always resets `boot_success=0` on every boot

## 3. External Dependencies and Assumptions

This section documents every external dependency, what the code assumes, where the assumption lives, and what breaks if it changes.

### GRUB Environment Manipulation

**Dependency**: `grub2-editenv` binary at hardcoded path

**Assumptions**:
- `grub2-editenv` exists in `$PATH` (invoked via `Command::new("grub2-editenv")` in `src/lib/grub.rs:16,109,127,144`)
- Takes arguments: `<path> list|set|unset [key=value]`
- `list` outputs `key=value\n` lines to stdout, one per line (parsed line-by-line in `grub.rs:21-26`)
- No output on empty vars (returns `Ok(None)` if var not found)
- Exit code 0 on success

**What breaks**:
- If binary renamed (`grub-editenv`), all GRUB var operations fail
- If output format changes (e.g., JSON, different delimiter), parsing fails silently or returns wrong values
- If error messages go to stdout instead of stderr, parser might treat them as vars

### GRUB Environment File Path

**Dependency**: `/boot/grub2/grubenv` as the GRUB environment file

**Assumptions**:
- GRUB env lives at `/boot/grub2/grubenv` (hardcoded in `grub.rs:8`)
- File is writable when `/boot` is mounted rw

**What breaks**:
- If GRUB env moves (e.g., `/boot/efi/EFI/fedora/grubenv` on UEFI systems), all GRUB var operations target wrong file
- If file permissions prevent writes, `set` operations fail with unclear errors
- Different distros place grubenv in different locations (Debian: `/boot/grub/grubenv`, UEFI: various paths)

### Container Detection

**Dependency**: `systemd-detect-virt --container`

**Assumptions**:
- Binary exists in `$PATH` (invoked in `main.rs:110`)
- Exit code 0 means container, non-zero means not container
- Cached in `OnceLock` for performance (assumes environment doesn't change mid-run)

**What breaks**:
- If binary missing, defaults to non-container (logs error, continues)
- If exit codes change semantics, container detection inverts
- If running under nested virtualization, may misdetect

### bootc Status JSON Structure

**Dependency**: `bootc status --booted --json`

**Assumptions**:
- Binary exists in `$PATH` (`handler.rs:20`)
- JSON has structure: `{"status": {"booted": {"image": <value>}}}` (`handler.rs:41-44`)
- If `status.booted.image` is non-null, system is bootc; if null/absent, system is rpm-ostree
- Exit code 0 on success

**What breaks**:
- If JSON schema changes (e.g., `image` renamed to `container_image`), detection breaks
- If `bootc status` is not installed, falls back to None (no deployment manager detected)
- If `--booted` flag behavior changes (e.g., returns multiple deployments), parsing may fail

### rpm-ostree Rollback Command

**Dependency**: `rpm-ostree rollback`

**Assumptions**:
- Binary exists in `$PATH` (`handler.rs:82`)
- Accepts `rollback` subcommand with no additional args
- Exit code 0 on success
- Actually performs rollback (no dry-run)

**What breaks**:
- If `rollback` subcommand removed or renamed, rollback fails
- If command requires flags (e.g., `--reboot`), behavior changes
- If exit code 0 doesn't guarantee rollback success, system may reboot without rolling back

### bootc Rollback Command

**Dependency**: `bootc rollback`

**Assumptions**:
- Binary exists in `$PATH` (`handler.rs:82`)
- Accepts `rollback` subcommand with no additional args
- Exit code 0 on success
- Compatible semantics with `rpm-ostree rollback`

**What breaks**:
- Same risks as rpm-ostree rollback

### journalctl Rollback Detection

**Dependency**: `journalctl -b -1 -u greenboot-healthcheck.service`

**Assumptions**:
- `journalctl` exists in `$PATH` (`main.rs:170`)
- `-b -1` means "previous boot" (if boot ID not persistent, may return empty)
- `-u greenboot-healthcheck.service` filters to this unit
- Output contains "Rollback successful" string if rollback occurred (`main.rs:198`)
- UTF-8 encoded output

**What breaks**:
- If journal doesn't persist across boots (e.g., `Storage=volatile`), `-b -1` returns empty
- If service name changes, filter matches nothing
- If success message changes (e.g., "Rollback completed"), detection fails
- If multiple lines contain "Rollback successful", still returns `true` (correct)

### /proc/mounts Parsing

**Dependency**: `/proc/mounts` format

**Assumptions**:
- File exists at `/proc/mounts` (`mount.rs:11`)
- Format: `<device> <mountpoint> <fstype> <options> ...` whitespace-separated (`mount.rs:24`)
- `/boot` is a line with mountpoint as field 2 (index 1)
- Options field (index 3) contains `rw` or `ro`
- `rw` without `ro` means read-write; `ro` means read-only (`mount.rs:27`)

**What breaks**:
- If `/proc/mounts` format changes (unlikely, stable kernel ABI)
- If `/boot` is not mounted, returns `MountInfoError` (treated as error, not "unmounted")
- If options field has unexpected format (e.g., `rw,ro` both present), `rw` takes precedence (incorrect if mount is actually ro)

### mount Command for Remount

**Dependency**: `mount -o remount,rw /boot` and `mount -o remount,bind,ro /boot`

**Assumptions**:
- `mount` binary exists in `$PATH` (`mount.rs:42,78`)
- Flags: `-o remount,rw /boot` makes `/boot` read-write
- Flags: `-o remount,bind,ro /boot` makes `/boot` read-only with bind semantics
- Exit code 0 on success, stderr has error message on failure

**What breaks**:
- If `mount` command interface changes (unlikely)
- **Asymmetry risk**: `bind` flag only on ro path (`mount.rs:44` vs `mount.rs:80`). If `/boot` needs bind semantics for correct remount, the rw path may fail or behave incorrectly. Why is `bind` needed for ro but not rw? This is likely a bug or undocumented assumption about mount state.

### systemctl reboot

**Dependency**: `systemctl reboot`

**Assumptions**:
- `systemctl` binary exists in `$PATH` (`handler.rs:64`)
- `reboot` subcommand initiates immediate reboot
- No confirmation required

**What breaks**:
- If systemd not init system, command fails
- If `reboot` requires flags in future versions, may hang or prompt

### Script Discovery via Glob

**Dependency**: Filesystem glob in `/usr/lib/greenboot` and `/etc/greenboot`

**Assumptions**:
- Directories: `/usr/lib/greenboot/check/{required,wanted}.d`, `/etc/greenboot/check/{required,wanted}.d`, `{green,red}.d` (`greenboot.rs:13,26,27,47,78,91`)
- Glob pattern: `{path}*` matches all files in directory (`greenboot.rs:110`)
- Filter: file with `.sh` extension OR executable bit (`0o001` or `0o010` or `0o100`) (`greenboot.rs:118-119`)

**What breaks**:
- If scripts use other extensions (`.bash`, `.py`, no extension), they are only discovered if executable bit set
- If script is executable but not `.sh`, it runs directly (no bash interpreter)
- If directory structure changes (e.g., move to `/etc/greenboot.d/required`), discovery fails silently
- If symbolic links present, `glob` follows them (may run scripts from unexpected locations)

### Script Execution with bash -C

**Dependency**: `bash -C <script.sh>`

**Assumptions**:
- `bash` exists in `$PATH` (`greenboot.rs:153`)
- `-C` flag has specific meaning (prevents clobbering via `>|`, `>>|`, `<>|` redirects)
- Scripts are trusted to run with this flag

**What breaks**:
- **Likely bug**: The `-C` flag is meant to prevent accidental file clobbering. This is an unusual choice for running health check scripts. Likely intent was `-c` (run command string) or just `bash <script>`. If scripts rely on clobbering behavior, they may fail. If intent was security, `-C` doesn't provide it (scripts can still use `>|` to explicitly clobber).

### MOTD File Path

**Dependency**: `/etc/motd.d/boot-status`

**Assumptions**:
- Directory `/etc/motd.d` exists (`handler.rs:106`)
- File can be created/overwritten
- pam_motd or similar reads files from this directory

**What breaks**:
- If directory doesn't exist, write fails
- If pam_motd is not configured to read `/etc/motd.d`, MOTD never shown
- If file permissions prevent writes, MOTD update silently fails (error logged but not fatal)

### /run/ostree-booted Detection

**Dependency**: `/run/ostree-booted` file existence

**Assumptions**:
- File exists if system booted via ostree (bootc or rpm-ostree) (`handler.rs:15`)
- Absence means not ostree-based

**What breaks**:
- If ostree changes marker file location, detection fails
- If file exists but system is not actually ostree-managed (e.g., leftover from previous install), false positive

### Health Check Script Compatibility

**Dependency**: `02_watchdog.sh` calls `rpm-ostree status --json`

**Assumptions**:
- greenboot-rs uses `bootc status --booted --json` to detect deployment type
- Health check script `02_watchdog.sh:62` uses `rpm-ostree status --json` to get deployment timestamp
- On bootc systems, `rpm-ostree status` may not exist or have different schema

**What breaks**:
- On pure bootc systems without rpm-ostree, `02_watchdog.sh` fails
- If `rpm-ostree status --json` schema changes (e.g., `.deployments[0].timestamp` renamed), script fails
- This is a compatibility gap: greenboot-rs handles both bootc and rpm-ostree, but bundled scripts assume rpm-ostree

## 4. State Machine: Boot Counter Lifecycle

GRUB variables involved:
- `boot_counter`: integer, decremented on each failed boot
- `boot_success`: `0` (failure) or `1` (success)
- `greenboot_rollback_trigger`: `1` if set, unset otherwise

State transitions:

1. **Healthy boot**: `boot_counter` unset, `boot_success` unset
   - GRUB: does nothing (no `boot_counter` set)
   - greenboot-rs: runs health checks, sets `boot_success=1`, writes success MOTD

2. **First health check failure**: `boot_counter` unset
   - greenboot-rs: sets `boot_counter=<GREENBOOT_MAX_BOOT_ATTEMPTS>` (default 3), reboots
   - Next boot: GRUB decrements `boot_counter` to 2, resets `boot_success=0`

3. **Subsequent failures**: `boot_counter > 0`
   - greenboot-rs: health check fails, reboots
   - GRUB decrements `boot_counter` on each boot

4. **Counter exhausted**: `boot_counter = 0`
   - GRUB: sets `default=1` (boot second deployment), sets `boot_counter=-1`
   - If `greenboot_rollback_trigger=1`: greenboot-rs calls `bootc rollback` or `rpm-ostree rollback`, unsets trigger and counter, reboots
   - If trigger not set: manual intervention required (logs error, bails)

5. **Recovery**: health check passes
   - greenboot-rs: sets `boot_success=1`, unsets `boot_counter`

**Split-brain risk**: GRUB's `08_greenboot.cfg` decrements `boot_counter` on every boot if `boot_success=0`. greenboot-rs reads/writes `boot_counter` via `grub2-editenv`. These must agree on semantics:
- GRUB uses `boot_counter=0` as trigger to set `default=1`
- greenboot-rs checks `boot_counter <= 0` to trigger rollback
- If GRUB decrements to -1 and greenboot-rs expects 0, state machine breaks

**Rollback trigger semantics**: `greenboot_rollback_trigger` is set by `greenboot-set-rollback-trigger.service` early in boot (if `/etc` or `/var` updated). This signals "if we fail, rollback is safe." Without it, greenboot-rs refuses to rollback on counter exhaustion. This prevents rollbacks when no previous deployment exists.

## 5. Hardcoded Paths and Constants

| Path/Value | Location | Purpose | What Breaks If Changed |
|------------|----------|---------|----------------------|
| `/etc/greenboot/greenboot.conf` | `main.rs:16` | Config file path | Config not loaded, uses defaults |
| `/boot/grub2/grubenv` | `grub.rs:8` | GRUB environment file | All GRUB var operations fail |
| `grub2-editenv` | `grub.rs:16,109,127,144` | GRUB env editor binary | Cannot read/write GRUB vars |
| `systemd-detect-virt` | `main.rs:110` | Container detection | Falls back to non-container |
| `bootc` | `handler.rs:20,82` | Deployment manager | Detection fails, rollback fails on bootc systems |
| `rpm-ostree` | `handler.rs:82`, `02_watchdog.sh:62` | Deployment manager | Rollback fails on rpm-ostree systems |
| `journalctl` | `main.rs:170` | Journal query | Previous rollback detection fails |
| `/proc/mounts` | `mount.rs:11` | Mount state detection | Cannot detect /boot mount state |
| `mount` | `mount.rs:42,78` | Remount command | Cannot change /boot mount state |
| `systemctl` | `handler.rs:64` | Reboot command | Cannot reboot |
| `/etc/motd.d/boot-status` | `handler.rs:106` | MOTD file | MOTD not updated (non-fatal) |
| `/run/ostree-booted` | `handler.rs:15` | ostree system marker | Deployment detection fails |
| `/usr/lib/greenboot` | `greenboot.rs:13` | Script directory | Scripts not discovered |
| `/etc/greenboot` | `greenboot.rs:13` | Script directory (overrides) | Override scripts not discovered |
| `bash` | `greenboot.rs:153` | Script interpreter | .sh scripts cannot execute |
| `-C` flag | `greenboot.rs:153` | bash flag (noclobber) | Unknown impact (likely unintended) |
| `"Rollback successful"` | `main.rs:198` | Success message string | Previous rollback not detected |
| `GREENBOOT_MAX_BOOT_ATTEMPTS` | `main.rs:38,47` | Config key | Defaults to 3, case-sensitive |
| `DISABLED_HEALTHCHECKS` | `main.rs:57` | Config key | Defaults to empty list |
| `greenboot_rollback_trigger` | `grub.rs:91,99` | GRUB variable name | Rollback trigger not set/read |
| `boot_counter` | `grub.rs:27` | GRUB variable name | Boot counting breaks |
| `boot_success` | `grub.rs:63,73` | GRUB variable name | Success tracking breaks |

## 6. Coupling Risks and Fragility Analysis

### bash -C Flag for Script Execution

**Location**: `greenboot.rs:153`

**Issue**: Scripts with `.sh` extension are executed via `bash -C <script>`. The `-C` flag enables `noclobber` mode, which prevents accidental file overwrites via `>` redirects (requires explicit `>|`).

**Risk**: This is likely unintended. Common intents:
- `-c <string>`: Execute a command string (but here we're passing a file path, not a string)
- No flag: Just `bash <script>` (standard script execution)

**Impact**: Scripts that use `>` for redirection may fail unexpectedly. Scripts that expect clobbering will break. If intent was security, `-C` is insufficient (scripts can still use `>|` or `rm`).

**Fix**: Likely should be `bash <script>` or explicitly `bash -e <script>` if you want exit-on-error.

### Asymmetric Remount Flags

**Location**: `mount.rs:44` vs `mount.rs:80`

**Issue**:
- Read-only remount: `mount -o remount,bind,ro /boot`
- Read-write remount: `mount -o remount,rw /boot`

The `bind` flag appears only on the ro path.

**Risk**: The `bind` flag changes mount semantics (creates a bind mount). Why is this needed for ro but not rw? Possible explanations:
- Bug: `bind` was copy-pasted and should be removed
- Subtle requirement: `/boot` needs bind semantics for correct ro remount (but why?)
- If `/boot` is a bind mount, the asymmetry may cause the rw remount to target a different mount point

**Impact**: If `/boot` requires `bind` for correct remounting, the rw path may fail silently or remount the wrong mountpoint. If `bind` is unnecessary, it's harmless but confusing.

**Fix**: Investigate why `bind` is on ro path. If needed for both, add to rw. If not needed, remove from ro.

### INI Parsing of Bash-Syntax Config

**Location**: `main.rs:43-44` (config parsing), `greenboot.conf:11`

**Issue**: `greenboot.conf` uses bash array syntax: `DISABLED_HEALTHCHECKS=( "item1" "item2" )`. The code parses it as INI format (key-value pairs), then manually parses the bash array string via regex-like logic in `parse_bash_array_string()` (`main.rs:364-393`).

**Risk**:
- Config file is bash-sourceable (see `02_watchdog.sh:8`), but greenboot-rs treats it as INI
- Parser splits on whitespace and strips quotes (`main.rs:372-376`)
- Doesn't handle escaped quotes, nested parens, or bash expansion
- If config uses bash features (variables, command substitution), parser breaks silently

**Impact**: Scripts that `source` the config file can use full bash syntax, but greenboot-rs only handles simple `( "item1" "item2" )` arrays. Mismatch between expectations.

**Fix**: Either require pure INI format (breaking bash sourcing) or use a proper bash parser.

### Script Discovery Filtering

**Location**: `greenboot.rs:118-119`

**Issue**: Scripts are discovered if they have `.sh` extension OR any executable bit (`0o001`, `0o010`, `0o100`).

**Risk**:
- Scripts with other extensions (`.bash`, `.py`, no extension) are only discovered if executable
- Executable non-.sh files run directly (no bash interpreter). If script has `#!/usr/bin/python` shebang, it works. If it's a bash script without shebang, it fails.
- Non-executable `.sh` files are ignored (likely correct)

**Impact**: Inconsistent handling. If an admin adds a Python health check without setting executable bit, it's silently ignored. If they add `check.bash`, it's ignored unless executable.

**Fix**: Document that scripts must either end in `.sh` OR be executable. Consider warning about discovered non-.sh executables.

### with_boot_rw Panic Safety

**Location**: `main.rs:132-164`

**Issue**: `with_boot_rw()` remounts `/boot` rw, calls a closure, then remounts ro. If the closure panics, the ro remount is skipped (Rust unwinding bypasses the restore logic).

**Risk**: Panic in GRUB var operations leaves `/boot` mounted rw, violating security assumptions (read-only /boot prevents tampering).

**Impact**: Low in practice (GRUB var operations rarely panic), but a latent security issue.

**Fix**: Use `catch_unwind()` to ensure ro remount even on panic, or document that panics leave `/boot` rw.

### Error Handling Inconsistency

**Location**: Throughout codebase

**Issue**: Some failures use `bail!()` (abort execution), others log and continue:
- `run_diagnostics()`: required script failure bails, wanted script failure logs (`greenboot.rs:39,53`)
- `run_green()` / `run_red()`: errors collected but don't abort (`greenboot.rs:74,87`)
- `handle_motd()` failure: logged, doesn't abort (`main.rs:273`)

**Risk**: Inconsistent failure modes make debugging harder. Some non-fatal errors should maybe be fatal (e.g., MOTD write failure might indicate filesystem issues).

**Impact**: Low, but confusing. If a wanted script fails, the system continues. If MOTD write fails, you may not know the system is unhealthy until you check logs.

**Fix**: Document error handling policy. Consider adding a `--strict` mode that bails on any error.

### Health Check Script Compatibility Gap

**Location**: `handler.rs:14-53`, `02_watchdog.sh:62`

**Issue**: greenboot-rs detects bootc vs rpm-ostree and can call either's `rollback` command. However, the bundled health check script `02_watchdog.sh` calls `rpm-ostree status --json` to get deployment timestamp.

**Risk**: On pure bootc systems without rpm-ostree installed, `02_watchdog.sh` fails because `rpm-ostree` binary doesn't exist.

**Impact**: Watchdog health check always fails on bootc-only systems, triggering rollback. This breaks greenboot-rs on bootc.

**Fix**: Update `02_watchdog.sh` to detect deployment type (same logic as `handler.rs`) and call `bootc status --json` on bootc systems. Alternatively, make greenboot-rs provide deployment info to scripts via environment variables.

### Tests Requiring Root and System Paths

**Location**: `greenboot.rs:197-463`

**Issue**: Tests create directories in `/usr/lib/greenboot` and `/etc/greenboot`, requiring root permissions or failing if paths already exist.

**Risk**: Tests fail on non-root runs. Tests may interfere with system state if run on a live system.

**Impact**: CI requires root or mocking. Developers cannot run tests locally without sudo.

**Fix**: Use temporary directories for tests (see `mount.rs` tests for example with `tempfile::tempdir()`). Never write to system paths in tests.

### GRUB Boot Counter Race Condition

**Location**: `08_greenboot.cfg` vs `grub.rs`

**Issue**: GRUB decrements `boot_counter` early in boot, before greenboot-rs runs. greenboot-rs reads `boot_counter` to decide whether to reboot or rollback. If greenboot-rs reads the counter after GRUB has decremented it, there's a one-off discrepancy.

**Risk**: Assume config says `GREENBOOT_MAX_BOOT_ATTEMPTS=3`:
1. First failure: greenboot-rs sets `boot_counter=3`, reboots
2. Second boot: GRUB decrements to 2, greenboot-rs sees 2 (correct)
3. Third boot: GRUB decrements to 1, greenboot-rs sees 1 (correct)
4. Fourth boot: GRUB decrements to 0, sets `default=1`, greenboot-rs sees 0, triggers rollback

This is correct. But if greenboot-rs ever writes `boot_counter` mid-boot after GRUB has read it, the semantics diverge.

**Impact**: Low in current implementation (greenboot-rs only writes `boot_counter` on first failure or after success). But future changes could introduce races.

**Fix**: Document that `boot_counter` is written by greenboot-rs and read by both GRUB and greenboot-rs. GRUB decrements early, greenboot-rs reads later. Never write `boot_counter` mid-boot except on first failure.

### Config Parsing Default Value Duplication

**Location**: `main.rs:38` vs `main.rs:53`

**Issue**: Default for `GREENBOOT_MAX_BOOT_ATTEMPTS` is hardcoded twice:
- `max_reboot: 3` in struct initialization
- `3_u16` in error handler

**Risk**: If defaults diverge, behavior is inconsistent depending on whether config file exists but key is missing vs file doesn't exist.

**Impact**: Low (both are 3), but a maintenance hazard.

**Fix**: Use a constant: `const DEFAULT_MAX_REBOOT: u16 = 3;`.

## 7. Summary of Critical Fragility Points

For someone making changes, these are the highest-risk areas:

1. **GRUB variable semantics**: Any change to how `boot_counter`, `boot_success`, or `greenboot_rollback_trigger` are set/unset must account for both GRUB's `08_greenboot.cfg` and greenboot-rs's `grub.rs`. The two must agree on state transitions.

2. **Mount remount asymmetry**: Investigate why `bind` is on ro remount but not rw. This may be a latent bug.

3. **bash -C flag**: Likely wrong. Verify intent and fix if needed.

4. **Config format mismatch**: INI parser on bash-syntax config is fragile. Consider switching to pure INI or TOML.

5. **bootc vs rpm-ostree compatibility**: Health check scripts must handle both. Currently `02_watchdog.sh` only works on rpm-ostree.

6. **Hardcoded paths**: All paths in the table above are fragile to filesystem layout changes. Consider making paths configurable or using distro-agnostic discovery (e.g., search multiple grubenv locations).

7. **Error handling**: Inconsistent bail vs log-and-continue. Document policy and enforce it.

8. **Test root requirement**: Tests writing to `/usr/lib/greenboot` and `/etc/greenboot` must be refactored to use temporary directories.
