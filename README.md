# Anacron RS

This project is a Rust rewrite of Anacron. For the original Anacron project, see <https://github.com/cronie-crond/cronie/tree/master/anacron>.

More info on the usage of Anacron can be found at <https://www.man7.org/linux/man-pages/man8/anacron.8.html>
or in Youtube video at <https://www.youtube.com/watch?v=IIoF_ELr4jA>.

Anacron-rs is backwards compatible with the original Anacron with some important caveats.

- Only UTF-8 encoding is supported.
- The sendmail functionality isn't implemented.
- Error messages alongside exit codes emitted in the logs can be different to better explain what went wrong.
Sometimes warnings are used instead.
If the original anacron would've returned a non-zero exit code, then anacron-rs will do the same.
- In no-daemon mode, logs are also outputted to stdout/stderr (in addition to the syslog), similar to the behavior of `NO_MAIL_OUTPUT=true`.
- GNU-style long options are supported in addition to short options (for example `--help` and `--version`), while the original Anacron CLI only supports short options.
