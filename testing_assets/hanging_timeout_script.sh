#!/bin/bash
# Issue #83 repro: a health check that ignores SIGTERM and never exits.
# Used with GREENBOOT_CHECK_TIMEOUT to verify greenboot kills the check's
# whole process group and marks it failed instead of hanging forever.
trap -- '' TERM INT
echo "hanging check: sleeping forever"
while :; do
  sleep 3600 &
  wait $!
done
