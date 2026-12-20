#!/usr/bin/env bash
# Rebuilds Inter-Subset.otf from a full Inter-Regular.otf (pip install fonttools).
# Keeps Latin, Vietnamese, punctuation, arrows and the shapes the UI draws; other
# glyphs come from the system font fallback at runtime. 605 KB -> about 150 KB.
set -euo pipefail
src="${1:?usage: subset.sh /path/to/Inter-Regular.otf}"
cd "$(dirname "$0")"
pyftsubset "$src" \
  --unicodes="U+0020-007E,U+00A0-00FF,U+0100-017F,U+0180-024F,U+0300-036F,U+1EA0-1EF9,U+2000-206F,U+20AB,U+20AC,U+2116,U+2122,U+2190-2199,U+2212,U+2215,U+2219,U+221E,U+2248,U+2260,U+2264,U+2265,U+25A0-25FF,U+2713,U+2715" \
  --layout-features='kern,ccmp,mark,mkmk,locl,tnum' \
  --no-hinting \
  --output-file=Inter-Subset.otf
ls -l Inter-Subset.otf
