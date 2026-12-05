#!/usr/bin/env python3
"""Extract class/interface/enum declarations with extends/implements from php-src stubs."""
import os, re, subprocess, sys, glob

ROOT = os.environ.get("PHP_SRC_ROOT", os.path.expanduser("~/local/src/php-src"))
stubs = sorted(glob.glob(os.path.join(ROOT, "**", "*.stub.php"), recursive=True))

# Match a type declaration keyword sequence. We scan the file, and when we find a
# line starting (ignoring leading whitespace) with modifiers + class/interface/enum,
# we accumulate text until the first '{'.
DECL_RE = re.compile(
    r'^(?P<mods>(?:abstract\s+|final\s+|readonly\s+)*)'
    r'(?P<kind>class|interface|enum)\s+'
    r'(?P<name>[A-Za-z_\\][A-Za-z0-9_\\]*)'
    r'(?P<rest>.*)$', re.DOTALL)

def resolve(ref, cur_ns):
    """Resolve a name in an `extends`/`implements` list the way PHP does: a leading
    backslash is fully qualified, anything else is relative to the current namespace
    (no stub uses `use`)."""
    ref = ref.strip()
    if ref.startswith('\\') or not cur_ns:
        return ref.lstrip('\\')
    return cur_ns + '\\' + ref

def class_aliases(lines, i):
    """The names a class-level `/** @alias X */` docblock gives the class declared at line
    `i` (php-src's gen_stub: the engine registers `X` as a second name of the same class
    entry, so `ReflectionClass::getName()` of either spelling answers the declared name).
    Only the docblock directly above the declaration counts, attributes in between allowed;
    a method-level or function-level `@alias` is a different tag and never reaches here. The
    name is read as written, and one php-src stub spells it fully qualified without a leading
    backslash (`Dom\\DOMException`), so it is not resolved against the namespace."""
    j = i - 1
    while j >= 0 and (not lines[j].strip() or lines[j].lstrip().startswith('#[')):
        j -= 1
    if j < 0 or not lines[j].rstrip().endswith('*/'):
        return []
    end = j
    while j >= 0 and '/**' not in lines[j]:
        j -= 1
    if j < 0:
        return []
    doc = ' '.join(lines[j:end + 1])
    return [m.lstrip('\\') for m in re.findall(r'@alias\s+([A-Za-z_\\][A-Za-z0-9_\\]*)', doc)]

def parse_file(path):
    with open(path, encoding='utf-8', errors='replace') as fh:
        lines = fh.readlines()
    out = []
    i = 0
    n = len(lines)
    cur_ns = ""
    # The preprocessor conditions open at the current line (gen_stub copies a stub's
    # `#if`/`#ifdef` into the arginfo, so a class under one is registered only by a
    # build where it holds: `SodiumCryptoXofShake128State` needs a libsodium with XOF).
    guards = []
    while i < n:
        raw = lines[i]
        stripped = raw.lstrip()
        pp = re.match(r'#\s*(ifdef|ifndef|if|elif|else|endif)\b\s*(.*)', stripped)
        if pp:
            # One frame per open `#if`: the conditions of its branches so far, and the
            # condition in force, which for `#elif`/`#else` negates every earlier branch.
            op, cond = pp.group(1), pp.group(2).strip()
            if op in ('ifdef', 'ifndef'):
                cond = f'defined({cond})'
                cond = cond if op == 'ifdef' else f'!{cond}'
            if op in ('ifdef', 'ifndef', 'if'):
                guards.append({'seen': [cond], 'now': cond})
            elif op in ('elif', 'else') and guards:
                frame = guards[-1]
                parts = [f'!({c})' for c in frame['seen']] + ([cond] if op == 'elif' else [])
                frame['now'] = ' && '.join(parts)
                frame['seen'].append(cond)
            elif op == 'endif' and guards:
                guards.pop()
            i += 1
            continue
        # A `namespace` statement: `namespace X {`, `namespace X;`, `namespace {`, and
        # the same with the brace on a following line (`namespace Random` then `{`,
        # which random.stub.php and php_dom.stub.php use). Accumulate lines up to the
        # `{` or `;` so the name is read whatever the layout.
        if re.match(r'namespace\b(?!\\)', stripped):
            header = stripped
            j = i
            while not re.search(r'[{;]', header) and j + 1 < n:
                j += 1
                header += ' ' + lines[j].strip()
            nm = re.match(r'namespace\s*([A-Za-z_\\][A-Za-z0-9_\\]*)?\s*[{;]', header)
            if nm:
                cur_ns = (nm.group(1) or "").rstrip('\\')
                i = j + 1
                continue
        m = re.match(r'(abstract\s+|final\s+|readonly\s+)*(class|interface|enum)\s', stripped)
        if not m:
            i += 1
            continue
        # accumulate header until '{'
        header = stripped
        j = i
        while '{' not in header and j + 1 < n:
            j += 1
            header += ' ' + lines[j].strip()
        header = header.split('{', 1)[0]
        # collapse whitespace
        header = re.sub(r'\s+', ' ', header).strip()
        dm = DECL_RE.match(header)
        if dm:
            mods = dm.group('mods').strip()
            kind = dm.group('kind')
            name = dm.group('name')
            rest = dm.group('rest')
            # strip enum backing type ": int"/": string"
            rest = re.sub(r'^\s*:\s*(int|string)\b', '', rest)
            extends = []
            implements = []
            em = re.search(r'\bextends\s+(.+?)(?:\bimplements\b|$)', rest)
            if em:
                extends = [resolve(x, cur_ns) for x in em.group(1).split(',') if x.strip()]
            im = re.search(r'\bimplements\s+(.+)$', rest)
            if im:
                implements = [resolve(x, cur_ns) for x in im.group(1).split(',') if x.strip()]
            fqname = name.lstrip('\\')
            if cur_ns:
                fqname = cur_ns + '\\' + fqname
            out.append({
                'name': fqname,
                'ns': cur_ns,
                'kind': kind,
                'mods': mods,
                'extends': extends,
                'implements': implements,
                'aliases': class_aliases(lines, i),
                'guard': ' && '.join(g['now'] for g in guards),
                'file': os.path.relpath(path, ROOT),
                'line': i + 1,
            })
        i = j + 1
    return out

all_decls = []
for s in stubs:
    all_decls.extend(parse_file(s))

# dedupe by name (keep first); report duplicates
seen = {}
dups = []
for d in all_decls:
    key = d['name'].lower()
    if key in seen:
        dups.append((d['name'], d['file'], d['line']))
    else:
        seen[key] = d

# A relative parent name that resolves to no declaration, while its global tail does,
# is the stub's own slip (`class OpensslException extends Exception` inside
# `namespace Openssl`, whose arginfo registers it with `zend_ce_exception`): the
# engine's parent is the global class, so record that and say so.
for d in seen.values():
    for field in ('extends', 'implements'):
        fixed = []
        for ref in d[field]:
            tail = ref.rsplit('\\', 1)[-1]
            if ref.lower() not in seen and ref != tail and tail.lower() in seen \
                    and '\\' not in seen[tail.lower()]['name']:
                print(f"# {d['name']}: `{ref}` is no declaration; recorded as `{tail}`",
                      file=sys.stderr)
                ref = tail
            fixed.append(ref)
        d[field] = fixed

TEST_PREFIXES = ("ext/zend_test/", "ext/skeleton/", "ext/dl_test/", "sapi/")

# The release the stubs were read at: the checkout's HEAD, which must be a release tag.
# The table is that release's, so a class only php-src's development branch declares is
# never a row (#871): point `PHP_SRC_ROOT` at a checkout of the tag, not at master.
def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True,
                          check=True).stdout.strip()

try:
    tag = git("describe", "--tags", "--exact-match", "HEAD")
    tag_object = git("rev-parse", tag)
    commit = git("rev-parse", "HEAD")
except (OSError, subprocess.CalledProcessError):
    sys.exit(f"extract_hierarchy.py: {ROOT} is not a checkout of a release tag "
             "(set PHP_SRC_ROOT to one, e.g. a worktree of php-8.6.0)")

print(f"# total declarations parsed: {len(all_decls)}, unique names: {len(seen)}", file=sys.stderr)
if dups:
    print(f"# duplicate names: {dups}", file=sys.stderr)

# Emit TOML
def toml_list(xs):
    return "[" + ", ".join("'%s'" % x for x in xs) + "]"

rows = sorted(seen.values(), key=lambda d: (d['file'], d['line']))
print('# hierarchy.toml — builtin class/interface/enum hierarchy mined from php-src stubs')
print(f'# php-src tag: {tag} ({tag_object})')
print(f'# php-src commit: {commit}')
print('# Names preserve declared casing; Steins lowercases at its seam.')
print('# Namespaced names are fully-qualified (no leading backslash).')
print('# Test-only extensions (ext/zend_test, ext/skeleton, ext/dl_test, sapi/*) are EXCLUDED.')
print(f'# Total production declarations: {sum(1 for d in rows if not d["file"].startswith(TEST_PREFIXES))}')
print()
for d in rows:
    if d['file'].startswith(TEST_PREFIXES):
        continue
    flags = []
    if 'abstract' in d['mods']:
        flags.append('abstract = true')
    if 'final' in d['mods']:
        flags.append('final = true')
    flagstr = (", " + ", ".join(flags)) if flags else ""
    print(f'[[class]]')
    print(f"name = '{d['name']}'")
    print(f"kind = '{d['kind']}'")
    print(f'extends = {toml_list(d["extends"])}')
    print(f'implements = {toml_list(d["implements"])}')
    if flags:
        for fl in flags:
            k, v = fl.split(' = ')
            print(f'{k} = {v}')
    if d['aliases']:
        print(f'aliases = {toml_list(d["aliases"])}')
    if d['guard']:
        print(f"guard = '{d['guard']}'")
    print(f"source = '{d['file']}:{d['line']}'")
    print()
