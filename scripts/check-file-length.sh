#!/bin/sh
# Fails if a source file is longer than the limit in docs/CONTRIBUTING.md.
# Run from anywhere inside the repository: sh scripts/check-file-length.sh
set -eu
max=600
cd "$(git rev-parse --show-toplevel)"

# Tracked and new files, so it also works before a commit.
git ls-files --cached --others --exclude-standard -- \
  '*.rs' '*.ts' '*.tsx' '*.js' '*.jsx' '*.css' '*.sh' '*.ps1' '*.py' '*.sql' |
  {
    failed=0
    while IFS= read -r file; do
      [ -f "$file" ] || continue
      lines=$(wc -l <"$file")
      if [ "$lines" -gt "$max" ]; then
        echo "$file: $lines lines (limit $max)" >&2
        failed=1
      fi
    done
    if [ "$failed" -eq 0 ]; then echo "All source files are at most $max lines."; fi
    exit "$failed"
  }
