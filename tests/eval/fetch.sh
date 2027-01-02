#!/bin/bash
# Download the eval files listed in sources.tsv into files/, check each one
# against its SHA256, and make the .txt and .docx copies of Gutenberg texts.
# Safe to re-run: files already there are only checked.
set -euo pipefail
cd "$(dirname "$0")"
UA="vault-eval-fetch/1.0"
fail=0
while IFS=$'\t' read -r name url sha licence make note; do
  [[ -z "$name" || "$name" == \#* ]] && continue
  out="files/$name"
  if [[ ! -f "$out" ]]; then
    mkdir -p "$(dirname "$out")"
    curl -sSL --fail --retry 8 --retry-all-errors -A "$UA" -o "$out.part" "$url"
    mv "$out.part" "$out"
    # Wikimedia answers 429 to anything faster.
    if [[ "$url" == *wikimedia.org* ]]; then sleep 6; else sleep 1; fi
  fi
  got=$(shasum -a 256 "$out" | cut -d' ' -f1)
  if [[ "$sha" == "-" ]]; then
    printf 'HASH\t%s\t%s\n' "$name" "$got"
  elif [[ "$got" != "$sha" ]]; then
    echo "source changed: $name ($url). Re-check its queries and update the hash." >&2
    fail=1
    continue
  fi
  if [[ "$make" != "-" && ! -f "files/$make" ]]; then
    mkdir -p "files/$(dirname "$make")"
    # Keep the work itself, not the Project Gutenberg licence text around it.
    body=$(mktemp)
    awk '/^\*\*\* ?START OF/{on=1; next} /^\*\*\* ?END OF/{on=0} on' "$out" > "$body"
    case "$make" in
      *.txt) mv "$body" "files/$make" ;;
      *.docx) textutil -inputencoding UTF-8 -convert docx -output "files/$make" "$body" && rm "$body" ;;
    esac
  fi
done < sources.tsv
exit $fail
