#!/bin/bash
set -e

ANACRON="${1:-../target/release/anacron-rs}"

# Test only tabfile
$ANACRON -t anacrontab -T

# Test jobs from anacrontab, run in foreground
$ANACRON -f -n -d -t anacrontab -S spool

# $ANACRON -f -n -d -t failingtab -S spool

# Other example run: ../target/release/anacron-rs -d -t testtab2 -S spool
