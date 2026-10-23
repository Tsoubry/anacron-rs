# Notes

Notes about the process.

## Decisions

- Go for full backwards compatiblity with the exact same behavior or do you recreate it?
  - I chose to only support UTF-8 (Rust default) and no other encodings like ASCII to keep compatibility,
  they complicate things a lot, but it's technically possible. However all modern systems should use Unicode nowadays.
- Deciding on how close to keep to the original code. For instance:
  - Use libc/nix crates or use Rusts' std or a third-party crate?
  - There are some global variables for storing time info. However, it is really inconsistent
  and could cause undefined behavior.
  - Do error handling and follow best practices or not?
  - Use unsafe or not? You can do everything using libc, but then you have exactly the same result as the original,
  just in Rust now. So no point really in doing that.
  - To Panic or not? The original code uses process::exit(1), but Rust includes panic handling anyway in binary,
  so what to do?

## Code Conversion

### Quicksort for Sorting the Jobs

I could use the original qsort from libc. But that's unsafe and it's still not very readable.

### File Descriptors

At first I saw all these OwnedFd being used in C, didn't understand it but copied it all.
Later on I learned this is a best practice, the default way to read/write files with Rust is fine for normal users
but not secure for system tools.

### Safety and Correctness

Interesting article followed to check for things Rust doesn't guard directly for: <https://corrode.dev/blog/bugs-rust-wont-catch/>.

### Forking in Linux

Explain more

- Fork process for each job
- Daemon
- Exec

### Interesting and Very Weird Behavior in Exec

- See execv in Nix, it returns a Result<Infallible>. This is essentially a Result that will only error out.
However due to how exec functions work they never return in case of successful execution.
So Rust never even reaches that error.
Extremely weird. Makes it very hard/impossible to do correct and consistent error handling.
See [more about Rust's never type](https://lwn.net/Articles/1091015/).

### Signal Handling

- Signal handling mainly for receiving information back from the job that runs as a child process back to the parent.

### Very Pesky Bug

Something caused jobs to continue running even though they were already run that day and the spool file was updated.
Pretty weird bug that was very difficult for me to solve because unittests and local testing didn't find the cause.
Eventually I asked Github copilot with an advanced model and it found the bug see <https://github.com/Tsoubry/anacron-rs/tasks/a60cd0fd-045a-4c51-ad51-76cf09c63c9c>.
It was really not trivial to find.

Bugfix at commit `14a0110dd3e2b0bc191f23a1f4eff8d085af47f7`.

## Differences with the Original Anacron

- No sendmail functionality, I think it's an old, dated construct that no one uses anymore.
When running in no_daemon mode the functionality is the same as having set NO_MAIL_OUTPUT=true.
Setting this variable is no longer necessary.
- Binary sizes are different
  - Original: 34kb, uses glibc a lot which is dynamically linked.
  - Anacron-rs release: ~390kb, it only uses limited functionality from glibc.
  Most of the binary is the Rust std lib, which has many extra safety guarantees.
  - Minified Anacron-rs: ~145kb, this requires nightly rust and some special features.
  - Anacron-rs as static binary using the musl target: ~485kb.
- Idle memory usage: depends a lot on the metrics and OS/kernel version used.
On Ubuntu, the memory used by Anacron-rs was quite a bit lower than the original version.
- Code size:
  - Anacron: ~ 2100 lines
  - Anacron-rs: ~ 1700 lines
- Logger setup vs the original Anacron is slightly different:
  - explain() is an info! in Rust
  - complain() is not an error message but a warn! in Rust
  - die() is equal to a CriticalError and will log an error! in Rust

## Fuzzing

Tools to try:

- <https://github.com/uutils/coreutils/tree/37ac49ee35f52f8fad557911dba9f0e7f0b4ce1b/fuzz/uufuzz>

Inputs:

- cli args
- anacrontab
- spool files
- signals
- current time

Outputs:

- stdout/stderr + exitcodes
- syslog
- spool files

Tests:

- tabparsing + update_only
- job runs/scheduling. Includes signals, multiple anacron runs,...

## Other Remarks

- Lots of refactors were needed, sometimes it's better to start with something simple that works, refactor later.
- Some guidelines when encountering ownership and borrowing issues:
  - Use references if possible, but if you have larger structs with multiple fields and need lifetime annotations, reconsider.
  - Especially for Error types, Rcs are much more interesting as you don't need to own anything and at
  that point you don't care about performance anymore.
  - Start with static Oncelock for global mutate once, read only everywhere data.
  It's a double-edged sword, if you have solid control flow + order of operations they are great.
  Can bite if not and you will have panics in your code. But you an always refactor later.
  - Once you have your structure where you use e.g. &Job,
  it's very difficult to refactor when you need to add new fields with mutability.
  Interior mutability (Cell) to the rescue, which worked perfectly for me and didn't risk any mistakes due to control flow.
- FreeBSD should be supported, with a minor change (see the freebsd branch).
I'm just not able to compile and test it since I don't have the required setup.
- This project also compiles for Musl (use --target x86_64-unknown-linux-musl).

### Bugs in the Original Anacron I Found

- There seems to be a bug with the PREFERRED_HOUR, more specifically at the parsing part.
This is also reported by some other community member, but isn't fixed yet.
- The rng initialization method uses a seed that overflows the max size srandom expects because it uses current microseconds.
So the random delay isn't truly random and in fact is never working if the env variable RANDOM_DELAY is set.

### Why not Systemd Timers?

Here are genuine technical reasons to prefer anacron, beyond personal preference or tooling availability:

1. **Laptops and Desktops That Are Frequently Off or Suspended**
Anacron is designed for machines that aren't running 24/7.
If a job was scheduled while the machine was off, anacron runs it **on next boot** (after a configurable delay).
Systemd timers with `OnCalendar=` simply miss the window — you'd need to add `Persistent=true` to approximate this,
but anacron handles it more naturally as a first-class concept.

2. **You Only Care About "Daily/Weekly/Monthly" Granularity, Not Exact Times**
Anacron's model is deliberately coarse: *"run this once per N days."*.
It tracks the **last run date** in a timestamp file and doesn't care *when* during the day it runs.
This is simpler to reason about for maintenance tasks like log rotation, cache cleanup,
or backups where exact timing is irrelevant.

3. **Avoiding Thundering Herd on Multi-User or Shared Systems**
Anacron has a built-in **random delay** (`RANDOM_DELAY`) and a **start delay** (`delay` per job),
which naturally spreads jobs out after boot.
On a shared system where many users log in at once, this avoids all maintenance tasks hammering disk/network simultaneously.

4. **Simpler Auditing of "Was This Job Run Recently?"**
Anacron stores plain timestamp files (typically in `/var/spool/anacron/`).
It's trivially easy to check when a job last ran with `cat /var/spool/anacron/cron.daily`
— no `journalctl`, no `systemctl show`, just a date string. Useful in locked-down or audited environments.

5. **Running Jobs as a Non-Root User Without System-Level Configuration**
A regular user can run `anacron -t ~/.anacron/tab -S ~/.anacron/spool` entirely in their home directory
with **zero system privileges**.
Setting up a persistent user systemd timer requires `loginctl enable-linger` or root cooperation,
which isn't always possible (e.g., HPC clusters, shared hosting).

6. **Portability Across Unix-Like Systems**
If you're writing scripts or configurations that need to run on **macOS, BSDs, or older Linux distros**,
anacron is far more portable. Systemd is Linux-only, making anacron the better choice for cross-platform maintenance scripts.

7. **Embedded or Container-Adjacent Systems With Minimal Init**
On systems using a lightweight init (like `runit`, `s6`, or `openrc`) or in containers that run a minimal process tree,
anacron can be dropped in to handle periodic jobs without needing the full systemd stack running.

8. **It's much easier to run jobs sequentially with -s**

#### Summary Table

| Scenario | Anacron | Systemd Timer |
|---|---|---|
| Machine frequently off/sleeping | ✅ Native | ⚠️ Needs `Persistent=true` |
| Coarse daily/weekly granularity | ✅ Simple | ⚙️ Works but overengineered |
| Non-root user, no linger access | ✅ Yes | ❌ Restricted |
| Cross-platform (macOS/BSD) | ✅ Yes | ❌ Linux only |
| Easy last-run audit | ✅ Plain file | ⚙️ Requires journalctl |
| Spread load after boot | ✅ Built-in | ⚙️ Manual `RandomizedDelaySec=` |
