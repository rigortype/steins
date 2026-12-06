#!/usr/bin/env python3
"""Hold the curated return tables to the stubs at every tag of the PHP version window.

    python3 window_stub_check.py <php-src at php-8.4.x> <php-src at php-8.5.x> <php-src at php-8.6.0>

One checkout per window minor, oldest first, the pin last (issue #1162). For each row of
`resource_returns.toml`, every tag's stub must declare the function with no native return
type and a docblock `@return` equal to the row's `arms`; for each row of
`return_facts.toml`, every tag's stub must declare the function with the row's
`return_type` as its native return type. A function a tag does not declare is reported,
and counts as a disagreement: these rows carry no `since`.

Prints one line per tag and per disagreement, and exits 1 when there is any. Nothing is
written: the tables are curated, and their headers record the tags this was run at.
"""
import glob
import os
import re
import subprocess
import sys
import tomllib

HERE = os.path.dirname(os.path.abspath(__file__))


def tag_of(root):
    out = subprocess.run(['git', 'describe', '--tags', '--exact-match', 'HEAD'], cwd=root,
                         capture_output=True, text=True)
    return out.stdout.strip() if out.returncode == 0 else '(no tag)'


def functions(root):
    """Free function name (lowercased) -> (docblock `@return` or None, native return type
    or ''), over every non-test stub."""
    found = {}
    for path in sorted(glob.glob(os.path.join(root, '**', '*.stub.php'), recursive=True)):
        rel = os.path.relpath(path, root)
        if rel.startswith(('ext/zend_test/', 'ext/skeleton/', 'ext/dl_test/', 'sapi/')):
            continue
        with open(path, encoding='utf-8', errors='replace') as fh:
            lines = fh.read().splitlines()
        for i, line in enumerate(lines):
            m = re.match(r'\s*function\s+&?(\w+)\s*\(', line)
            if not m:
                continue
            sig = line
            j = i
            while not re.search(r'\)\s*(:\s*[^{;]+)?\s*[{;]', sig) and j + 1 < len(lines):
                j += 1
                sig += ' ' + lines[j].strip()
            native = re.search(r'\)\s*:\s*([^{;]+?)\s*[{;]', sig)
            k = i - 1
            while k >= 0 and (not lines[k].strip() or lines[k].lstrip().startswith('#[')):
                k -= 1
            doc_return = None
            if k >= 0 and lines[k].rstrip().endswith('*/'):
                end = k
                while k >= 0 and '/**' not in lines[k]:
                    k -= 1
                doc = ' '.join(lines[k:end + 1])
                r = re.search(r'@return\s+(\S+)', doc)
                doc_return = r.group(1) if r else None
            found.setdefault(m.group(1).lower(), (doc_return, native.group(1) if native else ''))
    return found


def main(roots):
    if len(roots) < 2:
        sys.exit('usage: window_stub_check.py OLDEST ... PIN (one php-src checkout per window minor)')
    with open(os.path.join(HERE, 'resource_returns.toml'), 'rb') as fh:
        resource = tomllib.load(fh)['function']
    with open(os.path.join(HERE, 'return_facts.toml'), 'rb') as fh:
        facts = tomllib.load(fh)['function']
    bad = []
    for root in roots:
        tag = tag_of(root)
        fns = functions(root)
        for row in resource:
            got = fns.get(row['name'].lower())
            if got is None:
                bad.append(f"{tag}: resource_returns `{row['name']}` is not declared")
            elif got != (row['arms'], ''):
                bad.append(f"{tag}: resource_returns `{row['name']}` is @return {got[0]} "
                           f"with native `{got[1]}`, the row says {row['arms']}")
        for row in facts:
            got = fns.get(row['name'].lower())
            if got is None:
                bad.append(f"{tag}: return_facts `{row['name']}` is not declared")
            elif got[1] != row['return_type']:
                bad.append(f"{tag}: return_facts `{row['name']}` returns `{got[1]}`, the row "
                           f"says `{row['return_type']}`")
        print(f'{tag}: {len(resource)} resource-return rows, {len(facts)} return-fact rows read')
    for line in bad:
        print(line)
    if bad:
        sys.exit(1)
    print('every row holds at every tag')


if __name__ == '__main__':
    main(sys.argv[1:])
