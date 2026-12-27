#!/usr/bin/env python3
"""Makes the files beside it from Readest's translations: only what this app says. Run it again when it says something new.

    python3 core/data/languages/make.py path/to/readest
"""
import gzip, json, pathlib, re, sys

here = pathlib.Path(__file__).parent
own = here.parents[2]
source = '\n'.join(f.read_text() for d in ('core/src', 'desktop/src', 'mobile/src') for f in (own / d).rglob('*.rs')).replace('\\"', '"')
locales = pathlib.Path(sys.argv[1]) / 'apps/readest-app/public/locales'
number = re.compile(r'_(zero|one|two|few|many|other)$')
english = json.loads((locales / 'en/translation.json').read_text())
known = {}

def forms(key):
    """What the app says for a key of Readest's in English, or nothing if it never does."""
    if key not in known:
        said = [english.get(f'{key}_{n}') for n in ('one', 'other')]
        said = [re.sub(r'</?\d+>', '', s) for s in said if s] or [english.get(key, key)]
        # A number is put in by the app: around it the words have to be there.
        known[key] = [s for s in said if all(part.strip() in source for part in re.split(r'\{\{\w+\}\}', s))] if '{{' in key else [s for s in said if f'"{s}"' in source or f'"{s}|' in source or f'|{s}|' in source]
    return known[key]

for file in sorted(locales.glob('*/translation.json')):
    if file.parent.name == 'en':
        continue
    plain, counted = {}, {}
    for key, value in json.loads(file.read_text()).items():
        value = re.sub(r'</?\d+>', '', value)
        n = number.search(key)
        said = forms(key[:n.start()] if n else key)
        if n and said:
            counted.setdefault(key[:n.start()], [said, {}])[1][n[1]] = value
        elif said and value != said[0]:
            plain[said[0]] = value
    text = json.dumps([plain, list(counted.values())], ensure_ascii=False, separators=(',', ':'), sort_keys=True)
    (here / f'{file.parent.name}.json.gz').write_bytes(gzip.compress(text.encode(), 9, mtime=0))
