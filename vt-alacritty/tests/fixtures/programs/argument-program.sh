#!/bin/sh
printf '\033]9;argv-%s-%s\007' "$#" "$*"
exec cat
