# About This Project

## Follow Along

![QR Code](images/qr-code.png)

Clone this project at <https://git.tutorrio.com/tanguy.soubry/anacron-rs>,
including the original source submodule:

```sh
git clone --recurse-submodules https://git.tutorrio.com/tanguy.soubry/anacron-rs
```

- You can click through links from the `ABOUT.md` file when following the presentation.
  That file is not currently included in this repository.
- Installing Rust will help you explore and experiment with the code.
- The original C code can also be found under [cronie/anacron](cronie/anacron).

## What Is Anacron?

Anacron runs periodic jobs on machines that might not be running all the time.
Unlike a scheduler that expects a machine to be on at an exact time, it checks
when each job last ran and runs overdue jobs when Anacron is next invoked.
Anacron itself must still be started, for example at boot or by another scheduler;
it does not automatically wake a suspended machine.

Jobs are configured in an [anacrontab](https://www.man7.org/linux/man-pages/man5/anacrontab.5.html)
with a period, delay, identifier, and command. Anacron records run dates in
timestamp files, typically under `/var/spool/anacron/`. It is useful for
maintenance tasks such as backups and cleanup, where daily or weekly execution
matters more than an exact time. See the [Anacron manual](https://www.man7.org/linux/man-pages/man8/anacron.8.html)
for usage and options.

Systemd timers can also run missed calendar jobs with `Persistent=true`, and
can randomize delays. Anacron offers a small, coarse-grained alternative:
plain timestamp files make last-run dates easy to inspect, job delays spread
out work, and `-s` runs jobs sequentially. It can also be invoked with a
user-owned tab and spool directory or on systems without systemd.

## Running Anacron

- See options with `./target/release/anacron-rs -h`
- Typically runs via Crond for the root user with tab under /etc/anacrontab
- Can also be triggered by Systemd
- As normal user, run with e.g. `./target/release/anacron-rs -d -q -s -t <tabfile> -S <spoolfile>`

## Interesting Points in the Code

- **Control flow:** [main.rs](src/main.rs#L29) main flow of the program to parse
  arguments, the tabfile and run over the jobs to launch them.
- **Sorting jobs:** [tabfile.rs](src/tabfile.rs#L99) uses Rust's
  `sort_unstable_by` and a [custom ordering](src/tabfile.rs#L269) rather than
  calling C's `qsort` through an unsafe interface.
- **File descriptors and locks:** [ops.rs](src/ops.rs#L54) opens timestamp
  files with restrictive permissions and close-on-exec. `OwnedFd` manages
  ownership and closing, while [fcntl locks](src/ops.rs#L82) prevent another
  Anacron process from running the same job. Owning a descriptor alone does
  not make file access secure; the permissions and locking matter too.
- **Forking and execution:** [main.rs](src/main.rs#L44) optionally daemonizes
  the process. [scheduling.rs](src/scheduling.rs#L448) forks for each job and
  [runs it through `/bin/sh`](src/scheduling.rs#L499). A successful `execv`
  replaces the child process and never returns; its result can only represent
  an execution error. The parent later observes the command's exit status.
  See also [the never type](https://lwn.net/Articles/1091015/).
- **Signals:** [scheduling.rs](src/scheduling.rs#L200) installs handlers for
  alarms, child status changes, and orderly termination. The parent
  [reaps finished children](src/scheduling.rs#L395) and updates their timestamps.
- **A tricky timestamp bug:** Reading a timestamp advanced the shared file
  offset; truncating the file did not reset it. The next write therefore
  produced an invalid timestamp, causing jobs to run again. The
  [fix rewinds before writing](src/ops.rs#L124). This was difficult to reproduce
  in local tests, and GitHub Copilot helped identify it.
- **Safety beyond the type system:** Rust prevents many classes of bugs, but
  not every logic or system-level mistake. This
  [article on bugs Rust won't catch](https://corrode.dev/blog/bugs-rust-wont-catch/)
  is a useful checklist.
- Internally, parsing of the anacrontab file happens in a completely different way
  from the original. Rust logic from std is mostly used instead of a regex. Rust has
  a regex crate but it bloats the binary and I wanted to implement it myself.

## Logging and Error Handling

In [logging.rs](src/logging.rs#L50), a custom implementation of the `log`
crate's `Log` trait approximates the original logging behavior. When syslog is
available, records are sent there; in the foreground they also go to stdout,
except errors, which go to stderr. Quiet mode suppresses informational and
more verbose foreground messages. Once the logger is set up, the rest of the
code can use the usual log macros.

The [log crate features](Cargo.toml#L17) set compile-time maximum levels:
debug in non-release builds and info in release builds. The
[runtime filter](src/logging.rs#L16) also selects debug or info based on
debug assertions.

The scheduler itself is single-threaded; jobs run in child processes rather
than worker threads. Logging is not offloaded to a separate thread by the `log`
crate: it calls the registered logger synchronously, and this implementation
sends to syslog and writes foreground output directly.

In [error.rs](src/error.rs#L13), `CriticalError` and `ProcessResult<T>`
provide project-specific error handling. At the application boundary,
`ProcessResult<()>` is [converted to `AppResult`](src/error.rs#L116), whose
[`Termination` implementation](src/error.rs#L100) logs or prints the error
using its `Display` implementation and returns an appropriate exit code.
Returning a standard `Result` from `main` would report errors using `Debug`
by default, rather than this custom reporting behavior.

## Challenges and Decisions

- **Compatibility versus idiomatic Rust:** The goal is to preserve behavior
  where practical while using Rust's standard library and safer abstractions
  rather than translating every C call directly. Some system operations still
  require `nix`, `libc`, or carefully scoped `unsafe` code.
- **Text encoding:** The port expects UTF-8 for parsing. ASCII is a subset of
  UTF-8, but other non-UTF-8 encodings are not supported.
- **Error handling:** Explicit results and descriptive errors make failures
  easier to follow, but deciding where to return an error, exit, or panic
  requires care in a system tool.
- **Ownership and state:** To avoid unnecessary lifetime complexity, `Rc` is
  useful for shared values such as the strings in
  [`CriticalError`](src/error.rs#L16). Retrofitting a file descriptor field
  into `Job` used [`Cell<Option<OwnedFd>>`](src/tabfile.rs#L41) for interior
  mutability, so scheduling can set it through a shared reference.
  `OnceLock` can model initialize-once state, but accessing it before
  initialization or trying to initialize it twice can still cause failures.
- **Iteration:** Starting with a simple working translation and refactoring it
  made it easier to learn which abstractions were actually needed.

## Differences with the Original Anacron

- The port does not implement sendmail. In no-daemon mode, output goes to
  stdout/stderr as well as syslog, similar to the original's
  `NO_MAIL_OUTPUT=true` behavior; setting that variable is unnecessary.
- The port expects UTF-8, and error messages and log levels can differ. The
  original's `explain()` roughly corresponds to `info!`, `complain()` to
  `warn!`, and `die()` to a `CriticalError` logged as an error.
- Binary and memory sizes depend on build options and environment. One set of
  measurements was approximately 34 KB for the dynamically linked original,
  390 KB for a Rust release, 145 KB for a specially minimized nightly build,
  and 485 KB for a static musl build. On one Ubuntu system, the port's idle
  memory usage was lower than the original's; these are not universal results.
- A rough earlier count was around 2,100 lines of C versus 1,700 lines of
  Rust. Counts vary with revisions and what is included.
- Original Anacron uses libc's obstack collection, which is unavailable when
  compiling for musl. Cronie carries a copy of the obstack code as a workaround;
  this Rust port uses other collections and avoids that issue when building
  with the musl target.
- The project can be built for musl with
  `--target x86_64-unknown-linux-musl`, with the target and required tooling
  installed. There is also support for FreeBSD.

### Bugs in the Original Anacron I Found

- In the original parser, `PREFERRED_HOUR` values that fail the numeric match are not rejected by
  that branch, and `24` is accepted even though hours normally range from 0
  to 23. The [Rust parser](src/tabfile.rs#L136) rejects both cases.
- An earlier note suspected that the original random seed overflowed because
  it used the current time in microseconds, preventing `RANDOM_DELAY` from
  working. The [original code](cronie/anacron/main.c#L451) actually uses
  `tv_usec`, the microsecond component of the current second, plus the PID;
  that observation alone does not establish an overflow or a broken delay.

## Tests

The project has unit tests alongside the implementation, including
[timestamp round trips](src/ops.rs#L273), as well as
[CLI integration tests](tests/cli_tests.rs) that run the binary. Run them with
`cargo test`.

Differential fuzzing against the C implementation would be valuable for
finding differences and bugs in both versions, but it is difficult and
time-consuming: behavior depends on time, processes, signals, and filesystem
state as well as input. Black-box fuzzing is one possible approach, but it is
not recommended as the sole comparison strategy because it gives limited
visibility into internal behavior and the causes of mismatches.
