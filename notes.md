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
- Deciding on how close to keep to the original code.
  - For instance: use libc/nix crates or use Rusts' std or a third-party crate?
  - There are some global variables for storing time info. However it is really inconsistent and could cause UB.
  - Do error handling and follow best practices or not?
  - Use unsafe or not?

## Code Conversion

### Quicksort for Sorting the Jobs

I could use the original qsort from libc. But that's unsafe and it's still not very readable.

### Using Chrono

I can save up about 50kb in binary size when leaving out Chrono: do it or not?

TODO
