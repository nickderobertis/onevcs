#!/usr/bin/env bash
# spike-gh-capture: does any credential appear in gh's debug output or in the records?
# Scans every file under the given directories for the signed-in token itself (read from
# `gh auth token` into memory, never printed), for anything shaped like a GitHub token, and
# lists the distinct forms the Authorization header took. Prints counts only.
#   spike/gh-capture/cred-scan.sh <dir> [...]
set -uo pipefail
tok=$(gh auth token)
files=$(find "$@" -type f | wc -l)
exact_files=$(grep -rlF -- "$tok" "$@" 2>/dev/null)
exact=$(printf '%s' "$exact_files" | grep -c .)
shaped=$(grep -rlE -- '(gh[opsur]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,})' "$@" 2>/dev/null | wc -l)
unset tok
echo "files scanned: $files"
echo "files containing the signed-in token: $exact"
printf '%s\n' "$exact_files" | grep . | sed 's|.*/|  name: |' 
echo "files containing a token-shaped string: $shaped"
echo "Authorization header values seen in debug output, by form:"
grep -rhaE '^> (\x1b\[[0-9;]*m)*Authorization' "$@" 2>/dev/null | python3 -I -c '
import re, sys, collections
forms = collections.Counter()
for line in sys.stdin:
    v = re.sub(r"\x1b\[[0-9;]*m", "", line).rstrip("\r\n").split(": ", 1)[1]
    scheme, _, cred = v.partition(" ")
    forms[scheme + " " + ("<only mask characters>" if cred and set(cred) == {"\u2588"} else "<NOT MASKED>")] += 1
for f, n in forms.items():
    print(f"  {n} x {f}")
'
