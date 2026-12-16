#!/usr/bin/env bash
# Read-only. Run from either checkout with the path to Voiceless as argument.
set -euo pipefail
if [[ $# != 1 ]]; then
    echo "usage: $0 /path/to/voiceless" >&2
    exit 2
fi
source_file="$(dirname "$0")/../src/noctalia.rs"
repo=$1
cmp "$source_file" "$repo/voiceless-ui/src/noctalia.rs"

# Compare each variant by scheme and mode. Parse the overlay's literal table
# without importing the application or running any code from the other repo.
python3 - "$source_file" "$repo" <<'PY'
import ast
from pathlib import Path
import re
import sys

rust, repo = map(Path, sys.argv[1:])
source = rust.read_text()
css = (repo / 'frontend/src/style.css').read_text().lower()
overlay = ast.parse((repo / 'contrib/eww-overlay/voiceless-overlay.py').read_text())
colors = next(ast.literal_eval(node.value) for node in overlay.body
              if isinstance(node, ast.Assign) and any(
                  isinstance(t, ast.Name) and t.id == 'PALETTES' for t in node.targets))
ids = ast.literal_eval(re.search(r'const SCHEMES:.*?=\s*(\[.*?\]);', source, re.S)[1])
def require_hex(file, rgb):
    if not re.search(rf'#{rgb}([0-9a-f]{{2}})?(?![0-9a-f])', (repo / file).read_text(), re.I):
        sys.exit(f'{file}: missing Noctalia #{rgb}')

for name in ids:
    for light, mode in enumerate(('dark', 'light')):
        if name == 'default':
            block = source.split(f'pub const {mode.upper()}: Palette = Palette {{')[1].split('};')[0]
            bg, text, accent = [re.search(rf'\b{role}: 0x(\w{{6}})ff', block)[1]
                                for role in ('bg', 'text', 'accent')]
            for file in ('frontend/src/style.css', 'desktop/ui/index.html'):
                require_hex(file, bg)
                require_hex(file, accent)
            if mode == 'dark':
                require_hex('contrib/eww-overlay/eww.scss', bg)
                require_hex('contrib/eww-overlay/eww.yuck', accent)
        else:
            arm = re.search(rf'\("{name}", {str(bool(light)).lower()}\) => \(([^)]+)\)', source)
            bg, card, text, accent = re.findall(r'0x([0-9a-f]{6})ff', arm[1])
            selector = f'[data-scheme="{name}"][data-theme="{mode}"]'
            rule = re.search(re.escape(selector) + r'\s*\{([^}]*)\}', css)
            for key, rgb in zip(('panel', 'surface', 'ink', 'sig'), (bg, card, text, accent)):
                if not rule or not re.search(rf'--{key}:\s*#{rgb}\b', rule[1]):
                    sys.exit(f'CSS {name} {mode}: expected --{key} #{rgb}')
        if colors[name][light] != (bg, '#' + text, '#' + accent):
            sys.exit(f'Eww {name} {mode}: expected {bg}, #{text}, #{accent}')
PY
echo 'Noctalia Rust module, CSS and Eww palettes match.'
