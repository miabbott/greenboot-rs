[32m INFO[0m Exec into agent container 'greenboot-rs-b90183'...
# Greenboot Shell → Rust Migration: Retirement & Deprecation Plan

**Status:** Draft — for team review  
**Date:** 2026-03-17  
**Repos:** [fedora-iot/greenboot](https://github.com/fedora-iot/greenboot) (shell, retiring) → [fedora-iot/greenboot-rs](https://github.com/fedora-iot/greenboot-rs) (Rust, canonical)

---

## Background

`greenboot-rs` is the Rust rewrite of the original shell-based `greenboot` and is now the active
implementation. The old shell repo already carries a deprecation notice in its README. However,
several concrete steps are needed to complete the transition cleanly at the Fedora packaging level
and for downstream users.

Key facts:

- The **RPM binary package name does not change** — both old and new source packages produce a
  binary RPM named `greenboot`. The `greenboot-rs` source package produces it via
  `%package -n greenboot`.
- The last shell-based release was **v0.15.9** (March 2025). All releases from **v0.16.0 onward**
  come from `greenboot-rs`.
- The old `greenboot` source package and the new `greenboot-rs` source package **currently coexist
  in Fedora dist-git**, both claiming to produce a `greenboot` binary RPM. This conflict must be
  resolved.
- The `fedora-iot/greenboot` GitHub repo will **remain open** (not archived) to preserve issue
  history and serve as a reference for legacy shell users.

---

## Decisions

| Question | Decision |
|---|---|
| Old Fedora source package (`greenboot`) | **Formally retire** via `fedpkg retire` |
| `greenboot-rs.spec` `Obsoletes`/`Provides` | **Audit and fix** to guarantee clean upgrades |
| `fedora-iot/greenboot` GitHub repo | **Enhance deprecation notice only** — do not archive |

---

## Phase 1 — Fix RPM Transition Metadata in `greenboot-rs.spec`

**Goal:** Guarantee that any user upgrading a system with the old shell-based `greenboot` installed
gets a clean, automatic transition to the Rust-based package via `dnf upgrade`.

**Must complete before Phase 2.**

### Current state

The `%package -n greenboot` subpackage in `greenboot-rs.spec` has no `Obsoletes` entries. The old
`greenboot.spec` (v0.15.9) declared several `Provides`/`Obsoletes` for its own historical
subpackages; those must be carried forward into `greenboot-rs.spec` when the old source package is
retired, otherwise users with those legacy subpackages installed will see broken dependencies.

### Changes required to `greenboot-rs.spec`

**In `%package -n greenboot`**, add:

```spec
# Transition from shell-based greenboot source package (last version: 0.15.9)
Obsoletes: greenboot < 0.16.0

# Carry forward historical subpackage transitions from the shell greenboot spec
Provides:  greenboot-auto-update-fallback
Obsoletes: greenboot-auto-update-fallback <= 0.12.0
Provides:  greenboot-grub2
Obsoletes: greenboot-grub2 <= 0.12.0
Provides:  greenboot-reboot
Obsoletes: greenboot-reboot <= 0.12.0
Provides:  greenboot-status
Obsoletes: greenboot-status <= 0.12.0
Provides:  greenboot-rpm-ostree-grub2
Obsoletes: greenboot-rpm-ostree-grub2 <= 0.12.0
```

**In `%package -n greenboot-default-health-checks`**, add:

```spec
# Transition from shell-based greenboot-default-health-checks (last version: 0.15.9)
Obsoletes: greenboot-default-health-checks < 0.16.0

# Carry forward from shell spec
Provides:  greenboot-update-platforms-check
Obsoletes: greenboot-update-platforms-check <= 0.12.0
```

**Notes:**
- `Provides: greenboot = %{version}` is **not needed** — it is automatically implied because the
  subpackage's name is `greenboot`.
- The `Obsoletes: greenboot < 0.16.0` bound must stay below the first `greenboot-rs`-sourced
  Fedora build to prevent the package from self-obsoleting.
- After these changes, `dnf upgrade` on a system with the old shell `greenboot` will automatically
  replace it with the Rust binary.

### Deliverable

A PR to `greenboot-rs` updating `greenboot-rs.spec`, followed by a Fedora dist-git build of
`greenboot-rs` landing in Rawhide (and all active Fedora/EPEL branches) **before** Phase 2 begins.

---

## Phase 2 — Retire the `greenboot` Source Package in Fedora dist-git

**Goal:** Remove the old shell-based source package from Fedora so only `greenboot-rs` produces the
`greenboot` binary RPM going forward.

**Prerequisite:** Phase 1 must be live in Fedora repos before this phase executes.

### Steps

1. **Send advance notice** to `fedora-devel@lists.fedoraproject.org` announcing the retirement.
   Suggested lead time: **2–4 weeks**. The notice should explain:
   - What is being retired and why
   - That the `greenboot` binary RPM continues to be provided by `greenboot-rs`
   - That existing installations will migrate automatically on `dnf upgrade`

2. **Run `fedpkg retire`** on every active branch of the old `greenboot` dist-git checkout.
   Start with the oldest branch and work toward `main`/Rawhide:

   ```bash
   fedpkg switch-branch <branch>
   fedpkg retire "Replaced by greenboot-rs (https://src.fedoraproject.org/rpms/greenboot-rs). \
   The Rust rewrite ships the same 'greenboot' binary RPM starting at v0.16.0. \
   See https://github.com/fedora-iot/greenboot for migration notes."
   ```

   This commits a `dead.package` file to each branch, which signals Koji and the compose tooling
   to stop processing the package, and updates the Fedora Package Database.

3. **Verify Koji blocking.** After retirement, confirm the old source package is blocked:

   ```bash
   koji list-pkgs --show-blocked --tag f42 --package greenboot
   # Expected: [BLOCKED] next to the old source package entry
   ```

   If not blocked automatically, open a ticket at
   [pagure.io/releng/fedora-scm-requests](https://pagure.io/releng/fedora-scm-requests).

4. **Audit comps and kickstart files.** Search Fedora's
   [comps XML](https://pagure.io/fedora-comps) and
   [spin kickstarts](https://pagure.io/fedora-kickstarts) for references to `greenboot`. Since the
   binary RPM name is unchanged, most references will continue to resolve correctly. Any reference
   to the *source package* name `greenboot` (rather than the binary RPM) needs updating to
   `greenboot-rs`.

5. **Remove from Anitya (Upstream Release Monitoring).** De-register the `fedora-iot/greenboot`
   upstream at [release-monitoring.org](https://release-monitoring.org) so it stops filing
   new-version bugs against the retired source package. Confirm that `fedora-iot/greenboot-rs`
   remains registered and correctly tracked.

---

## Phase 3 — Enhance the Deprecation Notice in `fedora-iot/greenboot`

**Goal:** Make the GitHub repo's existing deprecation notice comprehensive enough that any user who
finds the old repo understands exactly what happened and what to do next.

The current README notice is a good start. It should be extended to include:

- An explicit statement that **the Fedora `greenboot` package (v0.16.0+) is built from
  `greenboot-rs`**, so `dnf install greenboot` on a current Fedora system installs the Rust
  implementation.
- A link to the Fedora dist-git `dead.package` commit once Phase 2 is complete.
- A short migration checklist for anyone running the shell version on a self-managed or non-Fedora
  system.
- A pinned GitHub Discussion or issue for migration questions, to prevent them from filing as bug
  reports against a retired codebase.

---

## Phase 4 — Update `greenboot-rs` Documentation

**Goal:** Make `greenboot-rs` the unambiguous canonical home of the `greenboot` Fedora package.

Changes to `greenboot-rs/README.md`:

- Add a **"Relationship to the shell-based greenboot"** section explaining:
  - This repo is the successor to `fedora-iot/greenboot`
  - `dnf install greenboot` on Fedora 42+ installs the Rust implementation
  - A link to the old repo for historical/shell reference
- Update the Installation section to clarify that `greenboot-default-health-checks` is also
  provided by this source package

---

## Work Item Summary

| # | Phase | Task | Location | Notes |
|---|-------|------|----------|-------|
| 1 | 1 | Add `Obsoletes: greenboot < 0.16.0` to `%package -n greenboot` | `greenboot-rs.spec` | Required for clean upgrade path |
| 2 | 1 | Carry forward historical `Provides`/`Obsoletes` from old shell spec | `greenboot-rs.spec` | Prevents broken deps for legacy subpackage users |
| 3 | 1 | Add `Obsoletes: greenboot-default-health-checks < 0.16.0` to health-checks subpackage | `greenboot-rs.spec` | Mirrors item 1 for the health-checks subpackage |
| 4 | 1 | Build and push updated `greenboot-rs` to Fedora dist-git (all active branches) | Fedora dist-git | **Gate for Phase 2** |
| 5 | 2 | Post retirement announcement to `fedora-devel@` | Mailing list | 2–4 weeks before Phase 2 executes |
| 6 | 2 | Run `fedpkg retire` on old `greenboot` dist-git (all active branches) | Fedora dist-git | Oldest branch first |
| 7 | 2 | Verify Koji blocking; open releng ticket if needed | Koji / Pagure | |
| 8 | 2 | Audit comps/kickstarts for source package name references | fedora-comps, fedora-kickstarts | Binary name unchanged; likely low impact |
| 9 | 2 | Remove `fedora-iot/greenboot` from Anitya | release-monitoring.org | Prevents spurious version-bump bugs |
| 10 | 3 | Expand deprecation notice in `fedora-iot/greenboot` README | GitHub | Include dist-git retirement link once Phase 2 done |
| 11 | 3 | Open pinned GitHub Discussion for migration questions | GitHub | Keeps issues queue clean |
| 12 | 4 | Add "Relationship to shell greenboot" section to `greenboot-rs` README | `greenboot-rs/README.md` | |

---

## Risk: The Source Package Conflict Window

Both `greenboot` (shell, v0.15.9) and `greenboot-rs` (Rust, v0.16.x) currently exist in Fedora
dist-git and both claim to produce the `greenboot` binary RPM. This is a conflict that Koji's
compose tooling may already be flagging or resolving arbitrarily.

Phase 1 (the `Obsoletes` fix) resolves the conflict at the RPM transaction level. Phase 2
(retirement) resolves it at the source package level. **Do not allow a significant gap between
Phase 1 landing and Phase 2 executing.**

---

## What This Does Not Change

- The name of the binary RPM (`greenboot`) — unchanged
- The user-facing interface (check directories, config file, systemd units) — unchanged
- Support for the `greenboot-default-health-checks` subpackage — still provided by `greenboot-rs`
- Existing installations — they migrate automatically on the next `dnf upgrade` after Phase 1 lands
