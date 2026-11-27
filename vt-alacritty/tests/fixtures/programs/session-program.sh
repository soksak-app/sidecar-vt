#!/bin/sh
printf '\033]9;session-ready %s\007' "$$"
exec cat
