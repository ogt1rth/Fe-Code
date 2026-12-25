#!/usr/bin/env python3
"""Inventory pinned Cargo component declarations/notice bytes; not legal clearance."""
import argparse
import hashlib
import json
import re
import subprocess
from pathlib import Path
from collections import deque

MAX_NOTICE = 4 * 1024 * 1024
NOTICE = re.compile(r'^(licen[cs]e|copying|copyright|notice)([._ -].*|$)', re.I)


def bounded(root, rel):
    rel = Path(rel)
    if rel.is_absolute() or any(p in ('.', '..') for p in rel.parts):
        return None
    current = root
    for p in rel.parts:
        current = current / p
        if current.is_symlink():
            return None
    if not current.is_file() or current.stat().st_size > MAX_NOTICE:
        return None
    with current.open('rb') as f:
        data = f.read(MAX_NOTICE + 1)
    return data if len(data) <= MAX_NOTICE else None


def notices(pkg):
    root = Path(pkg['manifest_path']).parent
    # Nonrecursive, except an explicitly named LICENSES/ or REUSE LICENSES/.
    names = {p.name for p in root.iterdir() if NOTICE.fullmatch(p.name) and not p.is_dir()}
    for d in root.iterdir():
        if d.name.casefold() == 'licenses' and not d.is_symlink() and d.is_dir():
            names.update(p.relative_to(root).as_posix() for p in d.iterdir() if not p.is_dir())
    if pkg['license_file']:
        names.add(pkg['license_file'])
    result = []
    for name in sorted(names):
        data = bounded(root, name)
        if data is not None:
            result.append({'path': name, 'bytes': len(data), 'sha256': hashlib.sha256(data).hexdigest()})
    return result


def inventory(m, active):
    packages = {p['id']: p for p in m['packages']}
    nodes = {n['id']: n for n in m['resolve']['nodes']}
    start = next(p['id'] for p in m['packages'] if p['name'] == 'fe-code' and p['id'] in m['workspace_members'])
    seen, pending = set(), deque([(start, 'normal')])
    while pending:
        ident, usage = pending.popleft()
        if (ident, usage) in seen:
            continue
        seen.add((ident, usage))
        for dep in nodes[ident]['deps']:
            proc_macro = any('proc-macro' in t['kind'] for t in packages[dep['pkg']]['targets'])
            for kind in sorted({k['kind'] or 'normal' for k in dep['dep_kinds']}):
                if kind == 'dev':
                    continue
                role = 'build' if usage == 'build' or kind == 'build' or proc_macro else 'normal'
                pending.append((dep['pkg'], role))
    components = []
    workspace = set(m['workspace_members'])
    for ident in sorted({i for i, _ in seen}, key=lambda i: (packages[i]['name'], packages[i]['version'])):
        p = packages[ident]
        if (p['name'], p['version']) not in active:
            continue
        if ident in workspace:  # Code-OSS port/embedded data reviewed separately.
            continue
        declared = p['license']
        components.append({'name': p['name'], 'version': p['version'],
            'origin': 'pinned registry' if p['source'] and p['source'].startswith('registry+') else 'vendored path' if not p['source'] else 'other source',
            'usage': sorted(role for i, role in seen if i == ident), 'declared_license': declared,
            'notice_files': notices(p)})
    return components


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--target',required=True); ap.add_argument('--root',default='.')
    ap.add_argument('--native-grammar', action='store_true')
    ap.add_argument('--output',required=True)
    a=ap.parse_args(); root=Path(a.root)
    if not (root/'Cargo.lock').is_file():
        raise SystemExit('A complete source checkout/export containing Cargo.lock is required.')
    cmd=['cargo','metadata','--locked','--offline','--format-version','1','--filter-platform',a.target]
    if a.native_grammar:
        cmd+=['--features','fe-code/native-grammar-static']
    m=json.loads(subprocess.check_output(cmd,cwd=root))
    tree=['cargo','tree','--locked','--offline','-p','fe-code','--target',a.target,
        '--edges','normal,build','--prefix','none','--format','{p}']
    if a.native_grammar:
        tree+=['--features','native-grammar-static']
    labels=subprocess.check_output(tree,cwd=root,text=True).splitlines()
    active=set()
    for label in labels:
        if not label.strip(): continue
        match=re.match(r'^([^ ]+) v([^ ]+)(?: |$)',label)
        if not match: raise SystemExit(f'Unexpected Cargo tree label: {label!r}')
        active.add(match.groups())
    ids=[(p['name'],p['version']) for p in m['packages']]
    if any(ids.count(k)!=1 for k in active):
        raise SystemExit('Ambiguous source for a package name/version; inspect graph manually.')
    rows=inventory(m, active)
    report={'format':1,'target':a.target,'grammar':'native-static' if a.native_grammar else 'portable',
        'cargo_lock_sha256':hashlib.sha256((root/'Cargo.lock').read_bytes()).hexdigest(),
        'scope':'Cargo resolved normal/build component graph for fe-code; dev-only edges excluded. Runtime linkage, embedded assets, native system dependencies and legal obligations require separate review.',
        'components':rows}
    with open(a.output,'x',encoding='utf-8') as f:
        json.dump(report,f,ensure_ascii=True,indent=2);f.write('\n')
    missing=[f"{p['name']}@{p['version']}" for p in rows if not p['notice_files']]
    print(f"{len(rows)} components; {len(missing)} without a discovered dedicated notice file: {', '.join(missing)}")


if __name__ == '__main__':
    main()
