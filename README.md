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

Note that some AI was used, but mostly for reviewing, making improvements and test generation.
To keep the behavior as close as possible to the original, some trade-offs had to be made.
This means the code and some of the dependencies use `unsafe` for things like signal handling, libc calls etc.

You're welcome to report any issues and remarks.
