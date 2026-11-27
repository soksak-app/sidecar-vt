#!/bin/sh
stty raw -echo
cat "$(dirname "$0")/output"
printf '\033]9;terminal-state-case-end\007'
exec cat >/dev/null
