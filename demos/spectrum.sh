#!/usr/bin/env bash
# Demo: the spectrum, waterfall and scope of a built-in test signal, in a
# pane of this termmd. Prints the command it runs, starts it in the
# background and returns; PLACE gives other placement keys, DURATION stops
# it after that many seconds.
set -euo pipefail
cmd=(specan --demo --focus=no --place "${PLACE:-fixed=bottom-left w=50% h=50%}")
printf '\e[1m$ %s\e[0m\n' "${cmd[*]}"
"${cmd[@]}" &
if [[ -n ${DURATION:-} ]]; then
    pid=$!
    (sleep "$DURATION"; kill "$pid" 2>/dev/null) &
fi
