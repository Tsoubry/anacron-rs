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

At first I saw all these OwnedFd being used in clang, didn't understand it but copied it all.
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

### Signal Handling

- Signal handling mainly for receiving information back from the job that runs as a child process back to the parent.

## Differences with the Original Anacron

- No sendmail functionality, I think it's an old, dated construct that no one uses anymore.
When running in no_daemon mode the functionality is the same as having set NO_MAIL_OUTPUT=true.
Setting this variable is no longer necessary.
- Binary sizes are different
  - original: 34kb, but it uses libc a lot with is dynamically linked.
  - anacron-rs release: ~430kb, it only uses limited functionality from libc.
  Most of the binary is the Rust std lib, which has many extra safety guarantees.
  - minified anacron-rs: ~190kb, this requires nightly rust and some special features.
- Idle memory usage: depends a lot on the metrics and OS/kernel version used.
On Ubuntu, the memory used by Anacron-rs was quite a bit lower than the original version.
- Code size:
  - Anacron: ~ 2100 lines
  - Anacron-rs: ~ 1600 lines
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

### Bugs in the Original Anacron I Found

- There seems to be a bug with the PREFERRED_HOUR, more specifically at the parsing part.
This is also reported by some other community member, but isn't fixed yet.
- The rng initialization method uses a seed that overflows the max size srandom expects because it uses current microseconds.
So the random delay isn't truly random and in fact is never working if the env variable RANDOM_DELAY is set.
