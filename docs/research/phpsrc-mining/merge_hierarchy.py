#!/usr/bin/env python3
"""Merge `extract_hierarchy.py` runs at every tag of the PHP version window into one table.

    python3 merge_hierarchy.py hier-php-8.4.26.toml hier-php-8.5.11.toml hier-php-8.6.0.toml \
      > hierarchy.toml

One input per window minor, oldest first; the last is the pin, and its rows are the table.
A row absent at an older tag gets `since`, the first minor whose stubs declare it, so a
reader can tell a class every window minor has from one only the newer minors have
(issue #1162, owner decision D2 on #1160; the constants table derives `since` the same way,
ADR-0094 §2). The header records every tag with its object id and commit.

The merge refuses to write, and says which row and which column, when:

* a row common to two tags differs in a column `gen-catalog` emits (the declared casing of
  `name`, `kind`, `extends`, `implements`, `aliases`) and is not listed in `CHANGED`. A
  listed row takes `since` from the first tag whose row equals the pin's, so a consumer
  that demotes by `since` demotes the changed row too;
* a row an older tag declares is absent at a newer one: the table has no `until`, and a
  removed class is a decision to make by hand, not a row to drop;
* a row two tags share is declared by another extension at each (its `source` names
  another `ext/<dir>`, or moves in or out of `Zend/`). The extension is what an engine
  oracle reads to excuse a row its build lacks, from the pin's `source`, so a class that
  moved would be excused by the wrong extension on the older minors. None has moved
  inside php-8.4.26..php-8.6.0;
* two inputs are of the same minor, or are not in ascending order.

`final`, `abstract`, `guard` and the file and line of `source` are evidence the generator does not emit, so a
difference there is not a refusal (`Directory` and `ReflectionConstant` became `final` in
8.5, which no table carries).
"""
import re
import sys
import tomllib

# Rows whose emitted columns are allowed to differ inside the window, lowercased name ->
# the reason. Empty at php-8.4.26..php-8.6.0: no edge moved inside the window.
CHANGED = {}

EMITTED = ('name', 'kind', 'extends', 'implements', 'aliases')


def read(path):
    with open(path, encoding='utf-8') as fh:
        text = fh.read()
    tag = re.search(r'^# php-src tag: (php-(\d+)\.(\d+)\.\d+\S*) \(([0-9a-f]{40})\)$', text, re.M)
    commit = re.search(r'^# php-src commit: ([0-9a-f]{40})$', text, re.M)
    if not tag or not commit:
        sys.exit(f'merge_hierarchy.py: {path} has no `php-src tag`/`php-src commit` header; '
                 'it is not an extract_hierarchy.py run')
    rows = {}
    for row in tomllib.loads(text)['class']:
        rows[row['name'].lower()] = row
    return {
        'path': path,
        'text': text,
        'tag': tag.group(1),
        'minor': (int(tag.group(2)), int(tag.group(3))),
        'object': tag.group(4),
        'commit': commit.group(1),
        'rows': rows,
    }


def extension(row):
    """The extension a row's `source` belongs to: `ext/<dir>`, or `Zend`."""
    parts = row['source'].split('/')
    return '/'.join(parts[:2]) if parts[0] == 'ext' else parts[0]


def emitted(row):
    return tuple(tuple(row.get(c, [])) if c in ('extends', 'implements', 'aliases')
                 else row[c] for c in EMITTED)


def main(paths):
    if len(paths) < 2:
        sys.exit('usage: merge_hierarchy.py OLDEST.toml ... PIN.toml (one per window minor)')
    runs = [read(p) for p in paths]
    for a, b in zip(runs, runs[1:]):
        if a['minor'] >= b['minor']:
            sys.exit(f"merge_hierarchy.py: {a['tag']} then {b['tag']}: give one tag per minor, "
                     'oldest first')
    pin = runs[-1]
    problems = []
    since = {}
    for key, row in pin['rows'].items():
        # The first tag from which the row is present at every later tag, and the first
        # from which it equals the pin's row.
        present_from = len(runs) - 1
        while present_from > 0 and key in runs[present_from - 1]['rows']:
            present_from -= 1
        equal_from = len(runs) - 1
        while equal_from > present_from and \
                emitted(runs[equal_from - 1]['rows'][key]) == emitted(row):
            equal_from -= 1
        if equal_from != present_from:
            if key not in CHANGED:
                old = runs[equal_from - 1]['rows'][key]
                cols = [c for c in EMITTED if emitted(old)[EMITTED.index(c)]
                        != emitted(row)[EMITTED.index(c)]]
                problems.append(f"`{row['name']}` differs between {runs[equal_from - 1]['tag']} "
                                f"and {runs[equal_from]['tag']} in {', '.join(cols)}; list it in "
                                'CHANGED with the reason, or fix the miner')
        for a, b in zip(runs[present_from:], runs[present_from + 1:]):
            if extension(a['rows'][key]) != extension(b['rows'][key]):
                problems.append(f"`{row['name']}` moved from {extension(a['rows'][key])} at "
                                f"{a['tag']} to {extension(b['rows'][key])} at {b['tag']}")
        for older in runs[:present_from]:
            if key in older['rows']:
                problems.append(f"`{row['name']}` is declared at {older['tag']}, absent at a "
                                'later tag and back at the pin')
        if equal_from > 0:
            since[key] = '%d.%d' % runs[equal_from]['minor']
    for run in runs[:-1]:
        for key, row in run['rows'].items():
            if key not in pin['rows']:
                problems.append(f"`{row['name']}` is declared at {run['tag']} and not at "
                                f"{pin['tag']}: the table has no `until`")
    for key in CHANGED:
        if key not in pin['rows']:
            problems.append(f'CHANGED lists `{key}`, which is no row at {pin["tag"]}')
    if problems:
        sys.exit('merge_hierarchy.py: refusing to write\n  ' + '\n  '.join(sorted(set(problems))))

    out = []
    current = None
    for line in pin['text'].splitlines():
        if line.startswith('# php-src commit: '):
            out.append(line)
            out.append('# Window: the stubs at every tag below were read, oldest first, and merged by')
            out.append('# merge_hierarchy.py. A row absent at an older tag carries `since`, the first')
            out.append('# minor whose stubs declare it; a row without one is declared at every tag.')
            for run in runs:
                out.append(f"# window tag: {run['tag']} ({run['object']}) commit {run['commit']}")
            changed = ', '.join(sorted(CHANGED)) or 'none'
            out.append(f'# Rows whose generated columns change inside the window: {changed}')
            counts = {}
            for v in since.values():
                counts[v] = counts.get(v, 0) + 1
            spelled = ', '.join(f'{n} since {m}' for m, n in sorted(counts.items())) or 'none'
            out.append(f'# Rows newer than {runs[0]["tag"]}: {spelled}')
            continue
        m = re.match(r"name = '(.*)'$", line)
        if m:
            current = m.group(1).lower()
        if line.startswith('source = ') and current in since:
            out.append(f"since = '{since[current]}'")
        out.append(line)
    sys.stdout.write('\n'.join(out) + '\n')
    print('merge_hierarchy.py: ' + ', '.join(f"{r['tag']} {len(r['rows'])} rows" for r in runs)
          + f'; since: {dict(sorted(counts.items()))}', file=sys.stderr)


if __name__ == '__main__':
    main(sys.argv[1:])
