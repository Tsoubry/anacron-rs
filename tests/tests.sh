#!/bin/bash
set -e

# ANACRON=$(which anacron)
ANACRON=../target/release/anacron-rs

# Test only tabfile
$ANACRON -t anacrontab -T

# Test jobs from anacrontab, run in foreground
$ANACRON -f -n -d -t anacrontab -S spool
