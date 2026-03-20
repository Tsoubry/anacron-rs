#!/bin/bash
set -e

# Test only tabfile
anacron -t anacrontab -T

# Test jobs from anacrontab, run in foreground
anacron -f -n -d -t anacrontab -S spool
