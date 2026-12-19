// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! One environment for every harness `dotnet` process.
//!
//! Nerdbank.GitVersioning appends version variables to `GITHUB_ENV` from
//! several MSBuild nodes at once. A torn line fails the Actions step after
//! the build has succeeded. Removing `GITHUB_ENV` leaves the runner's file
//! untouched. `NBGV_SetCloudBuildVersionVars=false` is also required:
//! version 3.10.94 still runs that target when `GITHUB_ACTIONS` is set, and
//! it throws if the path is empty. `MSBUILDDISABLENODEREUSE` stops a worker
//! node from staying alive, and holding locks, after this process exits.

use std::ffi::OsStr;
use std::process::Command;

/// Passed to every harness build, publish and `run` that invokes MSBuild.
pub(crate) const CLOUD_BUILD_VERSION_VARS_OFF: &str = "-p:NBGV_SetCloudBuildVersionVars=false";

/// `dotnet` with the CI shield applied. Callers add their own arguments.
pub(crate) fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    shield(&mut command);
    command
}

/// Hide the runner's `GITHUB_ENV` and refuse MSBuild node reuse.
pub(crate) fn shield(command: &mut Command) {
    command
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("NUGET_XMLDOC_MODE", "skip")
        .env("MSBUILDDISABLENODEREUSE", "1")
        .env_remove("GITHUB_ENV");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_helper_hides_github_env_and_disables_node_reuse() {
        let mut command = Command::new("true");
        command.env("GITHUB_ENV", "/runner/set_env");
        shield(&mut command);
        let mut saw_github_env = false;
        let mut saw_node_reuse = false;
        for (key, value) in command.get_envs() {
            if key == "GITHUB_ENV" {
                saw_github_env = true;
                assert!(value.is_none());
            } else if key == "MSBUILDDISABLENODEREUSE" {
                saw_node_reuse = value == Some(OsStr::new("1"));
            }
        }
        assert!(saw_github_env);
        assert!(saw_node_reuse);
        assert_eq!(
            CLOUD_BUILD_VERSION_VARS_OFF,
            "-p:NBGV_SetCloudBuildVersionVars=false"
        );
    }

    #[test]
    fn no_harness_dotnet_process_is_built_outside_the_helper() {
        let src = crate::repo_root().join("xtask/src");
        let mut files = std::fs::read_dir(&src)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("rs"))
            .collect::<Vec<_>>();
        files.sort();
        for path in files {
            let name = path.file_name().unwrap().to_string_lossy();
            let text = std::fs::read_to_string(&path).unwrap();
            if name != "dotnet_ci.rs" {
                assert!(
                    !text.contains("Command::new(\"dotnet\")")
                        && !text.contains("Command::new(dotnet")
                        && !text.contains("Command::new(&dotnet"),
                    "{name} starts dotnet outside dotnet_ci::command"
                );
            }
        }
        // These files invoke MSBuild. Each one must turn the cloud-build
        // target off, or a partial line can still be written when the
        // variable is present and the property is absent.
        for name in [
            "access_oracle.rs",
            "asset_oracle.rs",
            "config_oracle.rs",
            "console_client.rs",
            "http_oracle.rs",
            "live.rs",
            "oracle.rs",
            "schema.rs",
            "yengine_tokens.rs",
        ] {
            let text = std::fs::read_to_string(src.join(name)).unwrap();
            assert!(
                text.contains("dotnet_ci::command"),
                "{name} does not use the helper"
            );
            assert!(
                text.contains("CLOUD_BUILD_VERSION_VARS_OFF")
                    || text.contains("-p:NBGV_SetCloudBuildVersionVars=false"),
                "{name} builds without turning cloud build version vars off"
            );
        }
        let workflows = crate::repo_root().join(".github");
        for relative in [
            "workflows/live.yml",
            "workflows/ci.yml",
            "actions/live-setup/action.yml",
        ] {
            let text = std::fs::read_to_string(workflows.join(relative)).unwrap();
            for line in text.lines() {
                let trimmed = line.trim();
                assert!(
                    !trimmed.contains("dotnet build")
                        && !trimmed.contains("dotnet publish")
                        && !trimmed.contains("dotnet run"),
                    "{relative} runs dotnet directly: {trimmed}"
                );
            }
        }
        let setup =
            std::fs::read_to_string(workflows.join("actions/live-setup/action.yml")).unwrap();
        let failures = setup_text_failures(&setup);
        assert!(
            failures.is_empty(),
            "the live setup text lost a pinned behaviour:\n{}",
            failures.join("\n")
        );
    }

    /// Every pin the live setup's text must carry, reported as the failures
    /// it is missing or carries the wrong number of times. Empty means the
    /// text still pins each behaviour the setup depends on, including the
    /// Q800 retry. [`the_setup_pins_catch_the_wrong_implementations`] drives
    /// wrong implementations through this same list, so a pin that can no
    /// longer go red cannot hide inside a green suite.
    fn setup_text_failures(text: &str) -> Vec<String> {
        let mut failures = Vec::new();
        // The height walk and D157: the clone stays blobless, the ids come
        // from the tree-only raw log with rename detection off, and only
        // the version.json blobs are fetched.
        let wanted = [
            ("git clone --filter=blob:none", "the clone is blobless"),
            (
                "git log -m --raw",
                "the version.json ids come from the tree-only raw log",
            ),
            ("--no-renames", "rename detection stays off"),
            (
                "actions/cache/restore@",
                "the Rust build restores without saving",
            ),
            ("version\\.json", "only the version.json blobs are fetched"),
            ("cat-file --batch", "the blobs are fetched through cat-file"),
            (
                "jolt=\"$(pin OpenSim-Tranquillity-jolt)\"",
                "the jolt pin is read from REFERENCES.md",
            ),
            (
                "\"$(repository OpenSim-Tranquillity-jolt)\"",
                "the jolt row's own URL is used",
            ),
            (
                "remote.jolt.promisor true",
                "the jolt remote stays a promisor",
            ),
            // Q800: the retry helper, its four attempts and its waits, its
            // one line per retry, and the low-speed exports that bound a
            // transfer that is open but stalled.
            ("retry() {", "the retry helper exists"),
            (
                "local backoffs=(15 30 60)",
                "the waits are 15, 30 and 60 seconds",
            ),
            ("if \"$@\"; then", "the retry runs the command"),
            (
                "[ \"$attempt\" -gt \"${#backoffs[@]}\" ]",
                "the retry gives up once the backoffs run out",
            ),
            ("sleep \"$delay\"", "the retry waits between attempts"),
            ("attempt=$((attempt + 1))", "the retry counts every attempt"),
            (
                "::warning::$label failed on attempt $attempt of 4",
                "one line prints per retry",
            ),
            (
                "::error::$label failed after $attempt attempts",
                "the final failure prints one line",
            ),
            (
                "export GIT_HTTP_LOW_SPEED_LIMIT=1000",
                "the low-speed limit is exported",
            ),
            (
                "export GIT_HTTP_LOW_SPEED_TIME=60",
                "a stalled transfer fails in about a minute",
            ),
            (
                "rm -rf \"$dest\"\n          git clone --filter=blob:none",
                "the clone removes a failed attempt's remnant first",
            ),
            (
                "retry \"blobless clone of $url\" clone_blobless \"$url\" \"$dest\"",
                "the blobless clone retries",
            ),
            (
                "retry \"jolt fetch of $rev\" git -C \"$dest\" fetch --no-tags --filter=blob:none jolt",
                "the jolt fetch retries",
            ),
            (
                "retry \"checkout back of $main\" git -C \"$dest\" checkout --detach \"$main\"",
                "the checkout back to the main revision retries",
            ),
        ];
        for (needle, why) in wanted {
            if !text.contains(needle) {
                failures.push(format!("{why}: the setup text is missing {needle:?}"));
            }
        }
        let refused = [
            (
                "rev-list --objects",
                "listing every object would download every blob",
            ),
            ("git clone \"$url\"", "a plain clone would fetch every blob"),
        ];
        for (needle, why) in refused {
            if text.contains(needle) {
                failures.push(format!("{why}: the setup text must not contain {needle:?}"));
            }
        }
        // Both checkouts of the pinned revision (clone_at and add_revision)
        // and both version.json blob fetches are retried.
        let counted = [
            (
                "retry \"checkout of $rev\" git -C \"$dest\" checkout --detach \"$rev\"",
                2,
                "both checkouts of the pinned revision retry",
            ),
            (
                "retry \"version.json blobs of $rev\" fetch_version_blobs \"$dest\"",
                2,
                "both version.json blob fetches retry",
            ),
        ];
        for (needle, want, why) in counted {
            let found = text.matches(needle).count();
            if found != want {
                failures.push(format!(
                    "{why}: the setup text carries {needle:?} {found} times, want {want}"
                ));
            }
        }
        failures
    }

    /// A pin suite that cannot go red is decoration. Each mutation below is
    /// a wrong implementation of the setup; every one must turn
    /// [`setup_text_failures`] red *with the pin that names it*, so a stale
    /// pin, or an unrelated one firing instead, cannot pass as a catch. The
    /// first six are the shapes the 18 December 2026 merge-queue failures
    /// could hide behind; the last four are the self-review's: a guard that
    /// retries three times, a loop that never runs the command, a counter
    /// that skips an attempt, and a retry that never waits.
    #[test]
    fn the_setup_pins_catch_the_wrong_implementations() {
        let workflows = crate::repo_root().join(".github");
        let setup =
            std::fs::read_to_string(workflows.join("actions/live-setup/action.yml")).unwrap();
        // Each entry is (name, the text to change, the changed text, the
        // pin whose failure must name the change).
        let mutations = [
            (
                "the jolt fetch unwrapped",
                "retry \"jolt fetch of $rev\" git -C \"$dest\" fetch",
                "git -C \"$dest\" fetch",
                "retry \"jolt fetch of $rev\" git -C \"$dest\" fetch --no-tags --filter=blob:none jolt",
            ),
            (
                "the backoffs changed",
                "local backoffs=(15 30 60)",
                "local backoffs=(10 20 30)",
                "local backoffs=(15 30 60)",
            ),
            (
                "the low-speed limit removed",
                "export GIT_HTTP_LOW_SPEED_LIMIT=1000",
                "export GIT_HTTP_LOW_SPEED_TIME=60",
                "export GIT_HTTP_LOW_SPEED_LIMIT=1000",
            ),
            (
                "the clone removes the destination after cloning",
                "rm -rf \"$dest\"\n          git clone --filter=blob:none",
                "git clone --filter=blob:none\n          rm -rf \"$dest\"",
                "rm -rf \"$dest\"\n          git clone --filter=blob:none",
            ),
            (
                "one checkout unwrapped",
                "retry \"checkout of $rev\" git -C \"$dest\" checkout --detach \"$rev\"\n          retry \"version.json blobs",
                "git -C \"$dest\" checkout --detach \"$rev\"\n          retry \"version.json blobs",
                "retry \"checkout of $rev\" git -C \"$dest\" checkout --detach \"$rev\"",
            ),
            (
                "a version.json fetch unwrapped",
                "retry \"version.json blobs of $rev\" fetch_version_blobs \"$dest\"\n          # Checking back",
                "fetch_version_blobs \"$dest\"\n          # Checking back",
                "retry \"version.json blobs of $rev\" fetch_version_blobs \"$dest\"",
            ),
            (
                "the guard retries three times",
                "[ \"$attempt\" -gt \"${#backoffs[@]}\" ]",
                "[ \"$attempt\" -ge \"${#backoffs[@]}\" ]",
                "[ \"$attempt\" -gt \"${#backoffs[@]}\" ]",
            ),
            (
                "the loop never runs the command",
                "if \"$@\"; then",
                "if :; then",
                "if \"$@\"; then",
            ),
            (
                "the counter skips an attempt",
                "attempt=$((attempt + 1))",
                "attempt=$((attempt + 2))",
                "attempt=$((attempt + 1))",
            ),
            (
                "the retry never waits",
                "sleep \"$delay\"",
                "true",
                "sleep \"$delay\"",
            ),
        ];
        for (name, old, new, pin) in mutations {
            assert!(
                setup.contains(old),
                "the mutation {name:?} no longer matches the setup text; update it with the setup"
            );
            let mutated = setup.replace(old, new);
            assert_ne!(mutated, setup, "the mutation {name:?} changed nothing");
            let failures = setup_text_failures(&mutated);
            let tagged = format!("{pin:?}");
            assert!(
                failures.iter().any(|failure| failure.contains(&tagged)),
                "the setup pins did not catch {name:?} with the pin that names it; failures: {}",
                failures.join("; ")
            );
        }
    }

    /// The text of one function in the setup's run block: from its opening
    /// line to the first line that is exactly eight spaces and a closing
    /// brace, which is how the run block ends a function.
    #[cfg(unix)]
    fn helper_body(text: &str, opening: &str) -> String {
        let start = text
            .find(opening)
            .unwrap_or_else(|| panic!("{opening} is not in the setup text"));
        let rest = &text[start..];
        let end = rest
            .find("\n        }\n")
            .map(|index| index + "\n        }\n".len())
            .unwrap_or_else(|| panic!("{opening} has no closing brace"));
        rest[..end].to_string()
    }

    /// The behavioural test the text pins cannot be. It slices the retry
    /// helper and the clone attempt out of the setup text, drives them with
    /// stub commands and a `sleep` that records the waits instead of
    /// performing them, and compares the observables: four attempts with
    /// the 15, 30 and 60 second waits on a command that always fails, the
    /// non-zero exit that propagates, success after two failures, no wait
    /// on a first success, and the clone removing a stale destination
    /// first. Skipped on Windows, where the setup's bash never runs (the
    /// live workflow is Linux-only).
    #[cfg(unix)]
    #[test]
    fn the_retry_helper_retries_four_times_and_propagates_the_exit_code() {
        let setup = std::fs::read_to_string(
            crate::repo_root().join(".github/actions/live-setup/action.yml"),
        )
        .unwrap();
        let dir = std::env::temp_dir().join(format!("ferroan-q800-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("retry.sh"), helper_body(&setup, "retry() {")).unwrap();
        std::fs::write(
            dir.join("clone.sh"),
            helper_body(&setup, "clone_blobless() {"),
        )
        .unwrap();
        std::fs::write(dir.join("harness.sh"), HARNESS).unwrap();
        let output = Command::new("bash")
            .arg(dir.join("harness.sh"))
            .arg(&dir)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(output.status.success(), "the harness failed:\n{stderr}");
        let mut lines = stdout.lines();
        assert_eq!(
            lines.next(),
            Some("always-fail attempts=4 sleeps=15,30,60 rc=1 warnings=3 errors=1")
        );
        assert_eq!(
            lines.next(),
            Some("fail-twice attempts=3 sleeps=15,30 rc=0 warnings=2 errors=0")
        );
        assert_eq!(
            lines.next(),
            Some("first-try attempts=1 sleeps= rc=0 warnings=0 errors=0")
        );
        assert_eq!(
            lines.next(),
            Some("stale-dest leftover=gone rc=0 clone=yes")
        );
        assert_eq!(
            lines.next(),
            None,
            "the harness printed more than four lines"
        );
    }

    /// The harness the behavioural test drives. It records the waits
    /// through a `sleep` function, counts the command's attempts through a
    /// file, stubs `git` for the clone scenario, and prints one observable
    /// line per scenario for the test to compare.
    #[cfg(unix)]
    const HARNESS: &str = r#"
set -u
dir="$1"
rec="$dir/record"
att="$dir/attempts"
out="$dir/out"
gitargs="$dir/gitargs"
: > "$rec"
: > "$att"
: > "$out"
: > "$gitargs"

sleep() { printf '%s\n' "$1" >> "$rec"; }

# shellcheck source=/dev/null
source "$dir/retry.sh"
# shellcheck source=/dev/null
source "$dir/clone.sh"

count() { grep -c -- "$1" "$out"; }
attempts_of() { wc -l < "$att" | tr -d ' '; }
sleeps_of() { awk '{printf "%s%s", (NR>1?",":""), $0}' "$rec"; }

# A command that always fails: four attempts, the three waits, the final
# error line, and a non-zero exit.
: > "$rec"
: > "$att"
: > "$out"
always_fails() { printf 'x\n' >> "$att"; return 1; }
rc=0
retry "always fails" always_fails > "$out" 2>&1 || rc=$?
printf 'always-fail attempts=%s sleeps=%s rc=%s warnings=%s errors=%s\n' \
  "$(attempts_of)" "$(sleeps_of)" "$rc" "$(count '::warning::')" "$(count '::error::')"

# Fails twice and succeeds on the third: two waits, a zero exit.
: > "$rec"
: > "$att"
: > "$out"
flaky() {
  local n
  n=$(attempts_of)
  n=$((n + 1))
  printf 'x\n' >> "$att"
  [ "$n" -ge 3 ]
}
rc=0
retry "flaky" flaky > "$out" 2>&1 || rc=$?
printf 'fail-twice attempts=%s sleeps=%s rc=%s warnings=%s errors=%s\n' \
  "$(attempts_of)" "$(sleeps_of)" "$rc" "$(count '::warning::')" "$(count '::error::')"

# Succeeds on the first attempt: no wait and no retry line.
: > "$rec"
: > "$att"
: > "$out"
succeeds() { printf 'x\n' >> "$att"; return 0; }
rc=0
retry "first try" succeeds > "$out" 2>&1 || rc=$?
printf 'first-try attempts=%s sleeps=%s rc=%s warnings=%s errors=%s\n' \
  "$(attempts_of)" "$(sleeps_of)" "$rc" "$(count '::warning::')" "$(count '::error::')"

# The clone attempt removes a stale destination before cloning: git clone
# refuses a non-empty destination, so the removal is what lets a retry run
# at all.
git() { printf '%s\n' "$*" >> "$gitargs"; return 0; }
dest="$dir/stale"
mkdir -p "$dest/.git"
echo leftover > "$dest/leftover"
rc=0
clone_blobless "https://example.invalid/repo.git" "$dest" || rc=$?
leftover=kept
[ ! -e "$dest/leftover" ] && leftover=gone
clone_seen=no
case "$(head -1 "$gitargs" 2>/dev/null)" in
  "clone --filter=blob:none "*) clone_seen=yes ;;
esac
printf 'stale-dest leftover=%s rc=%s clone=%s\n' "$leftover" "$rc" "$clone_seen"
"#;
}
