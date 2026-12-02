---
name: verify-vault-updates
description: "Model-check concurrent snow-cli credential vault updates. Use when editing set_entry, delete_entries, their lock lifetime, snapshot loading, or atomic replacement, or when investigating lost credential updates."
---

# Verify concurrent credential vault updates

**Property.** After two successful updates to distinct credential keys finish, the vault retains both effects and all untouched entries.

**Harm.** A stale vault snapshot can silently erase a successful credential update or restore a deleted entry.

## Run the check

From the repository root, with Python 3 and Rust 1.89 or newer installed, run:

```sh
python3 .agents/skills/verify-vault-updates/scripts/check.py
```

The model checker is the bundled Rust harness, versioned with this skill. The baseline was reproduced with Python 3.15.0 and rustc 1.99.0. The command compiles the current Rust bodies of `set_entry` and `delete_entries` against modeled storage helpers in a temporary directory and normally finishes in about a second. It needs no Cargo dependencies, real credentials, or ServiceNow instance.

The checker enumerates runnable events by replaying every schedule prefix and branching on every enabled worker. A successful baseline prints two completed schedules for each pair, one pair of inserts and one insert with a deletion. Both pairs start with an existing file-mode vault and use distinct keys. The oracle compares the entire final credential map with the result of applying both updates to the initial map.

## Review coverage

Last synchronized with code at `eb14d916c2a96d11d22f0eb7761557fc14bfe30a`.

| Model event | Production code and assumption |
| --- | --- |
| `Lock`, `Unlock` | `src/config/vault.rs` functions `lock_path_for` and `acquire_vault_lock` choose one lock file for the shared directory. `src/config/encrypted_store.rs` function `acquire_exclusive_lock` takes an exclusive OS lock and returns its owning file. The model blocks a second acquisition until Rust drops the first guard. |
| `Load` | `src/config/vault.rs` function `load_or_create_for_write` reads the shared vault and returns a private snapshot. The modeled vault already exists, so the existence check in `delete_entries` always succeeds. |
| `Replace` | `src/config/vault.rs` function `save_payload` calls `src/config/encrypted_store.rs` function `write_atomic`. The shared map changes at the single rename. Temp-file creation, encryption and sync have no modeled effect on the shared map before that rename. |
| Local insert, remove and return | The harness compiles `set_entry` and `delete_entries` directly from `src/config/vault.rs`. Private changes between file operations can be grouped because the other worker cannot observe them. |

Before relying on a result, use `git diff eb14d916c2a96d11d22f0eb7761557fc14bfe30a -- src/config/vault.rs src/config/encrypted_store.rs` to check the mapped code, including worktree edits. Recheck the table whenever those helpers or the update functions change. The compiled functions automatically follow source edits that fit the harness. Update the harness when the production boundaries change, then rerun the baseline and the scratch checks. Move the sync commit forward only after confirming that the verification describes the covered code at the new commit. Use `/maintain-formal-verification-skill` if the covered code changed without a verification review.

A pass covers two successful calls against one existing vault, assuming a functioning exclusive lock and atomic replacement on the same filesystem. The model leaves out same-key conflicts, empty or missing vaults, other writers such as migration and mode switching, key handling, encryption, filesystem errors and process crashes.

## Interpret failures and check sensitivity

For an invariant failure, read the numbered events in order. Follow each worker's snapshot at `Load` and the map it installs at `Replace`. Compare the expected and observed maps to identify the lost effect. Verify that each event can occur in that order under the production lock and rename. An impossible step indicates a model mismatch. A compilation error, scheduler failure or timeout calls for checking the harness and coverage before drawing conclusions.

To exercise the failure path, copy `src/config/vault.rs` into a temporary directory. Add `drop(_lock);` in the copy of `set_entry` immediately before `save_payload(&file_key, &payload, &path)`. Run the same command with `--vault-source` pointing to that copy. Expect `FAIL: completed vault operations did not preserve both effects` with a stale replacement that loses a credential. Repeat with a fresh copy and add `drop(_lock);` inside `if changed` in `delete_entries`, just before its save. Expect the insert/delete pair to fail. Discard the copies and rerun the command against the checkout to confirm the baseline.
