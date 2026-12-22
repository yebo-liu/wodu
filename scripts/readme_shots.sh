#!/usr/bin/env bash
# Take the README's pictures again, from the invented documents in assets/.
#   ./scripts/readme_shots.sh        needs uv and a release build
set -euo pipefail
cd "$(dirname "$0")/.."
bin=$PWD/target/release/wodu
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# A home of its own: nothing of yours is read or shown.
mkdir -p "$work/Papers/Kestrel" "$work/Library/Application Support/wodu" "$work/.config/wodu"
cp -R assets/demo-notes "$work/Notes"
cp -R assets/demo-claude "$work/Claude"
cp assets/demo-manuscript.docx "$work/Papers/Kestrel/dune-migration-v3.docx"
for name in dune-migration-v2 response-to-reviewers cover-letter; do
  cp tests/fixtures/minimal.docx "$work/Papers/Kestrel/$name.docx"
done
tee "$work/Library/Application Support/wodu/config.toml" >"$work/.config/wodu/config.toml" <<'TOML'
[display]
smooth_scroll = false
[library]
folders = ["~/Notes", "~/Papers", "~/Claude"]
TOML

shot() { # picture, columns, rows, title, document, keys...
  local out=$1 cols=$2 rows=$3 title=$4 doc=$5
  shift 5
  uv run -q --with pyte --with pillow python3 scripts/screenshot.py \
    --out "assets/$out" --cols "$cols" --rows "$rows" --home "$work" \
    --wait 3 --delay 0.25 --settle 1.2 --title "$title" ${args:+--args="$args"} \
    "$bin" "$doc" "$@"
}
paper="$work/Papers/Kestrel/dune-migration-v3.docx"
note="$work/Notes/Kestrel Spit.md"

shot review.png 146 36 "wodu dune-migration-v3.docx" "$paper" "o" "ENTER" "R" "]c"
shot note.png 100 40 "wodu 'Kestrel Spit.md'" "$note"
shot finder.png 100 26 "Space f f" "$note" "SPACE f f" "SLEEP:1" "kes SPACE let"
shot tabs.png 100 26 "Space ," "$note" \
  ":e SPACE ${paper// /\\ } ENTER" "SLEEP:2" "]s ]s" ":e SPACE $work/Notes/Survey SPACE checklist.md ENTER" \
  "SLEEP:2" "SPACE ,"
shot citation.png 100 32 "Enter on a citation" "$paper" "]r ]r" "ENTER"
args="--images" shot figure.png 100 38 "]f" "$paper" "]f"
shot claude.png 110 32 "o" "$work/Claude/Claude on the storm winters.md" "o" "j j ENTER"
shot help.png 104 35 "?" "$paper" "?"

# The tour at the top of the README.
for dir in "$work/Library/Application Support/wodu" "$work/.config/wodu"; do
  rm -f "$dir/state.json"
  sed -i.bak 's/smooth_scroll = false/smooth_scroll = true/' "$dir/config.toml"
done
PYTHONDONTWRITEBYTECODE=1 uv run -q --with pyte --with pillow python3 scripts/demo.py \
  --out assets/demo.webp --home "$work" "$bin"
