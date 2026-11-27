#!/bin/sh
stty raw -echo
printf '\033[?2031h'
dd bs=1 count=9 >/dev/null 2>&1
printf '\033]11;?\033\\'
exec cat >/dev/null
