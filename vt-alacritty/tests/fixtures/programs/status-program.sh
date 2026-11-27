#!/bin/sh
stty raw -echo
printf '\033]7501;?\007'
answer=$(dd bs=1 count=9 2>/dev/null | od -An -tx1 | tr -d ' \n')
printf '\033]2;answer %s\007' "$answer"
printf '\007'
printf '\033]9;4;1;50\007'
printf '\033]9;Approval requested\007'
printf '\033]7501;state=blocked:kind=permission:app=agent\033\\'
dd bs=1 count=1 >/dev/null 2>&1
printf '\033]7501;state=working:app=agent\033\\'
exec cat >/dev/null
