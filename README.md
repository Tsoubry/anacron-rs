# Anacron RS

For the original Anacron project, see <https://github.com/cronie-crond/cronie/tree/master/anacron>

More info on the usage of Anacron can be found at <https://www.man7.org/linux/man-pages/man8/anacron.8.html>.
Also a good video on it <https://www.youtube.com/watch?v=IIoF_ELr4jA>

Anacron-rs is backwards compatible with the original Anacron with some important caveats.

- Only UTF-8 encoding is supported.
- The sendmail functionality isn't implemented (yet).
- Warning and error messages alongside exit codes emitted in the logs can be different in order to explain better what went wrong.
But when anacron-rs returns non-zero exit codes, they would've also been in the original anacron.
