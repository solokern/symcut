#!/usr/bin/env bash
# Rules that no compiler checks: nothing personal in the repository, and short source files.
#
# PRIVATE_TERMS may hold more words to look for, separated by `|`. They are matched in any
# letter case and never printed, so the list itself can stay out of the repository.
set -euo pipefail
cd "$(dirname "$0")/.."

max_lines=500
failed=0

fail() {
  echo "hygiene: $1" >&2
  failed=1
}

# Tracked and new files, without what .gitignore covers.
files() { git ls-files -z --cached --others --exclude-standard; }
search() { files | xargs -0 grep -IHnE "$@" /dev/null || true; }

# The two exceptions below are in the release workflow that dist generates.
homes=$(search -o '/(Users|home)/[A-Za-z0-9._-]+' | grep -vE ':/home/linuxbrew$' || true)
[[ -z $homes ]] || fail "home directories:"$'\n'"$homes"

emails=$(search -o '[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}' |
  grep -vE ':(375925959\+solokern@users\.noreply\.github\.com|admin\+bot@axo\.dev)$' || true)
[[ -z $emails ]] || fail "email addresses:"$'\n'"$emails"

if [[ -n ${PRIVATE_TERMS:-} ]]; then
  terms=$(search -il -- "$PRIVATE_TERMS" | sort -u)
  [[ -z $terms ]] || fail "private terms in:"$'\n'"$terms"
fi

while IFS= read -r -d '' file; do
  [[ $file == *.rs && -f $file ]] || continue
  lines=$(wc -l <"$file")
  ((lines <= max_lines)) || fail "$file has $((lines)) lines, the limit is $max_lines"
done < <(files)

((failed == 0)) && echo "hygiene: ok"
exit "$failed"
