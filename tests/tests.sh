#!/bin/bash
set -e

ANACRON="${1:-../target/release/anacron-rs}"

# Test only tabfile
$ANACRON -t anacrontab -T

# Test jobs from anacrontab, run in foreground
$ANACRON -f -n -d -t anacrontab -S spool

# $ANACRON -f -n -d -t failingtab -S spool

# sudo su
# ../target/release/anacron-rs -f -n -t testtab -S spool

# cargo build
# sudo su
# ../target/debug/anacron-rs -f -n -t testtab -S spool

