# Anacron RS

This project is a Rust rewrite of [Anacron](https://github.com/cronie-crond/cronie/tree/master/anacron).

For more info on the usage check out the [manpages](https://www.man7.org/linux/man-pages/man8/anacron.8.html).

Anacron-rs is backwards compatible with the original Anacron with some important caveats.

- Only UTF-8 encoding is supported.
- The sendmail functionality isn't implemented.
- Error messages alongside exit codes emitted in the logs can be different to better explain what went wrong.
Sometimes warnings are used instead.
If the original anacron would've returned a non-zero exit code, then anacron-rs will do the same.
- In no-daemon mode, logs are outputted to stdout/stderr (in addition to the syslog),
similar to the behavior of `NO_MAIL_OUTPUT=true`.

## Dates after 2038

The scheduler uses 64-bit Unix seconds and stores job dates in Anacron's `YYYYMMDD`
format. Local dates, daylight-saving transitions, and delayed job hours continue to
work after 2038 when the operating system, clock, and time zone data support those
dates. Anacron-rs reports an error if it cannot determine the local UTC offset,
rather than scheduling jobs in UTC.

On 32-bit GNU/Linux, the binary requires glibc 2.34 or newer; post-2038 operation
also requires a kernel supporting 64-bit time system calls. On 32-bit musl Linux,
the binary requires musl 1.2 or newer. The 32-bit `time_t` interfaces on other
libc implementations are not guaranteed to support dates after 2038. The
compatible spool format and the `time` crate's default date range limit dates to
four-digit years, through 9999.
