# Notes


On the process.

## Compiling the Original Anacron

Not so straightforward for non-clang developers.
Instructions are there.

1. I had to install automake first. Then run automake.sh
2. I had to run a script ./configure.sh with various configuration.
3. Then run make and make install.


## Decisions

- Go for full backwards compatiblity with the exact same behavior or do you recreate it?

## Code Conversion

### Quicksort for Sorting the Jobs

I could use the original qsort from libc. But that's unsafe and it's still not very readable.

