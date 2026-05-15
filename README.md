# Anacron RS

For the original Anacron project, see <https://github.com/cronie-crond/cronie/tree/master/anacron>

More info on the usage of Anacron can be found at <https://www.man7.org/linux/man-pages/man8/anacron.8.html>.
Also a good video on it <https://www.youtube.com/watch?v=IIoF_ELr4jA>

Anacron-rs is backwards compatible with the original Anacron with some important caveats.

- Only UTF-8 encoding is supported.
- The sendmail functionality isn't implemented (yet).
- Warning and error messages alongside exit codes emitted in the logs can be different to better explain what went wrong.
If the original anacron would've returned a non-zero exit code, then anacron-rs will do the same.
