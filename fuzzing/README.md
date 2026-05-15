# anacron differential fuzzer

Differential fuzzer for **anacron-rs** versus the original **anacron** binary.

Both binaries are invoked with identical fuzz-generated inputs; any disagreement
in exit code or spool-file state is recorded as a failing test case.

## Directory layout

```
fuzzing/
├── Cargo.toml          Rust project for the fuzzer binary
├── Containerfile       Multi-stage Podman/Docker build
├── run.sh              Helper script: build image + run container
├── seeds/
│   └── anacrontab.seed Reference anacrontab used for manual testing
└── src/
    ├── main.rs         Entry point and fuzzing loop
    ├── generator.rs    Input generation (anacrontab, spool files, CLI args)
    ├── report.rs       Failure-case persistence
    ├── rng.rs          Xorshift-64 PRNG
    └── runner.rs       Binary execution and output comparison
```

## What is fuzzed

| Input | Edge cases covered |
|---|---|
| **anacrontab** | Named periods (`@daily` … `@annualy`), numeric periods (0, 1, 7, 30, 365, u32::MAX, u32::MAX+1), invalid/overflowing delays, path-traversal identifiers, UTF-8/emoji identifiers, env vars with overflow values (`RANDOM_DELAY`, `START_HOURS_RANGE`, `PREFERRED_HOUR`), malformed lines |
| **Spool files** | Valid dates, ancient dates, far-future dates, invalid dates (Feb 30, month 13), non-ASCII bytes, null bytes, too-short files, too-long files |
| **CLI arguments** | `-T` (parse-only), `-u -f -d` (update-only), `-f -n -d` (run-jobs), job-name filters, combined flags |

Mail delivery (`MAILTO`) is intentionally excluded because anacron-rs does not
implement sendmail integration.

## Fuzz modes

| Mode | Args | What is compared |
|---|---|---|
| `ParseOnly` | `-T -t <tab>` | Exit code (both must agree: success or failure) |
| `ParseWithFilter` | `-T -t <tab> <job…>` | Exit code |
| `UpdateOnly` | `-u -f -d -t <tab> -S <spool>` | Exit code **and** spool-file dates |
| `RunJobs` | `-f -n -d -t <tab> -S <spool>` | Exit code **and** spool-file dates |

## Prerequisites

- **Rootless podman** installed and configured for your user.
- The host kernel must allow user namespaces (`/proc/sys/user/max_user_namespaces > 0`).

## Quick start

```bash
# From the repository root, build the image and run 10 000 iterations:
./fuzzing/run.sh

# Run 100 000 iterations with a fixed seed and longer timeout:
./fuzzing/run.sh -- --iterations 100000 --seed 12345 --timeout 60

# Inspect a failing case (written to ./fuzzing-results/case-N/):
cat fuzzing-results/case-1/discrepancies.txt
cat fuzzing-results/case-1/anacrontab
cat fuzzing-results/case-1/args.txt
```

## Building the fuzzer locally (without a container)

```bash
# Requires Rust 1.95+
cd fuzzing
cargo build --release
./target/release/anacron-fuzzer \
    --original /usr/sbin/anacron \
    --rust      /path/to/anacron-rs \
    --output    ./fuzzing-output
```

## Output format

Each discrepancy is saved to `output/case-N/` containing:

```
anacrontab              — the fuzz-generated tab file
args.txt                — the exact CLI arguments used
pre-spool/              — spool files written before the run
orig-stdout.txt         — original anacron stdout
orig-exit-code.txt      — original anacron exit code (or TIMEOUT / SIGNAL)
rust-stdout.txt         — anacron-rs stdout
rust-exit-code.txt      — anacron-rs exit code
orig-post-spool/        — spool files after original run
rust-post-spool/        — spool files after anacron-rs run
discrepancies.txt       — human-readable summary of all differences
```
