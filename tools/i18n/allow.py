#!/usr/bin/env python3
"""allow.py <code> key...   puts keys on the list of texts that may equal the English one for a language (after a human check)."""
import json, sys
from pathlib import Path
p = Path(__file__).resolve().parent / 'identical.json'
d = json.loads(p.read_text(encoding="utf-8"))
d.setdefault(sys.argv[1], [])
for k in sys.argv[2:]:
    if k not in d[sys.argv[1]]:
        d[sys.argv[1]].append(k)
p.write_text(json.dumps(d, ensure_ascii=False, indent=1) + '\n', encoding='utf-8', newline='\n')
