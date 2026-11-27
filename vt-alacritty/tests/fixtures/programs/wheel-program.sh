#!/bin/sh
stty raw -echo
cat "$(dirname "$0")/output"
printf '\033]9;wheel-case-ready\007'
got=
while :; do
  byte=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n')
  if [ "$byte" = 5a ]; then printf '\033]9;got:%s\007' "$got"; got=; else got="$got$byte"; fi
done
