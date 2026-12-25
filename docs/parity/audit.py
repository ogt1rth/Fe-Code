#!/usr/bin/env python3
"""Reproducibly inventory source-level FE/Code-OSS parity gaps.

Read only exact Git commits, not user settings, profiles, or project data.
Candidate registrations include view/command/config declarations and are conservative literal matches, not exhaustive
resolved runtime registries or proof of behavior. Every unmapped surface is
kept on the audit; exact source+native fixtures are required to mark parity.
"""
import argparse, collections, json, pathlib, re, subprocess
PIN="37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d"
HERE=pathlib.Path(__file__).resolve().parent

def git(root,*args): return subprocess.check_output(['git','-C',str(root),*args],text=True)
def tree(root,rev,path): return git(root,'ls-tree','-d','--name-only',f'{rev}:{path}').splitlines()
def show(root,rev,path): return git(root,'show',f'{rev}:{path}')
def literals(root,rev):
    # Explicit candidate declaration shapes only. Dynamic IDs, variables,
    # platform/feature predicates and computed configuration are not resolved.
    pattern=r"(id[[:space:]]*:[[:space:]]*['\"]|readonly ID[[:space:]]*=[[:space:]]*['\"]|registerCommand\([[:space:]]*['\"]|MenuId\.[A-Za-z]|['\"](editor|workbench|files|search|terminal|debug|git|extensions|chat|notebook|window|testing|scm)\.[A-Za-z0-9_.-]+['\"][[:space:]]*:)"
    out=git(root,'grep','-n','-I','-E',pattern,rev,'--','src/vs/editor','src/vs/workbench','src/vs/platform',':!*/test/*',':!*/tests/*',':!*.json',':!*.css',':!*.html',':!*.svg')
    commands=collections.defaultdict(set); settings=collections.defaultdict(set); menus=collections.defaultdict(set)
    cmd=re.compile(r"(?:\bid\s*:\s*|\breadonly ID\s*=\s*|\bregisterCommand\(\s*)['\"]([A-Za-z][A-Za-z0-9_.-]{2,160})['\"]")
    key=re.compile(r"['\"]((?:editor|workbench|files|search|terminal|debug|git|extensions|chat|notebook|window|testing|scm)\.[A-Za-z0-9_.-]+)['\"]\s*:")
    menu=re.compile(r"\bMenuId\.([A-Za-z][A-Za-z0-9_]+)")
    for line in out.splitlines():
        # git grep on rev:path:line:contents; keep only TypeScript source.
        parts=line.split(':',3)
        if len(parts)!=4: continue
        _,path,n,body=parts
        if not path.endswith('.ts') or not n.isdigit(): continue
        anchor=f'{path}:{n}'
        for m in cmd.finditer(body): commands[m.group(1)].add(anchor)
        for m in key.finditer(body): settings[m.group(1)].add(anchor)
        for m in menu.finditer(body): menus[m.group(1)].add(anchor)
    return commands,settings,menus

def source_summary(root,rev):
    main=show(root,rev,'crates/fe-app/src/main.rs')
    keys=show(root,rev,'crates/fe-settings/src/lib.rs')
    acts=dict(re.findall(r'Self::([A-Za-z][A-Za-z0-9_]*)\s*=>\s*"([^"]+)"',main))
    specs=sorted(set(re.findall(r'\bspec!\(\s*"([^"]+)"',keys)))
    return acts,specs

def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('reference',type=pathlib.Path);p.add_argument('--fe-revision',default='HEAD');p.add_argument('--reference-revision',default=PIN);a=p.parse_args()
    fe=HERE.parents[1];f_rev=git(fe,'rev-parse','--verify',a.fe_revision+'^{commit}').strip();r_rev=git(a.reference,'rev-parse','--verify',a.reference_revision+'^{commit}').strip()
    acts,keys=source_summary(fe,f_rev);fe_ids=set(acts.values());cmd,cfg,menu=literals(a.reference,r_rev)
    # The classifications identify review priority and broad observed subset,
    # not feature coverage percentages. Preserve every unclassified directory.
    known={
        'codeEditor':'native editor subset','files':'native Explorer/working-copy subset','workspace':'approved local root subset','workspaces':'multi-root subset','search':'native search/replace subset','commands':'native action registry subset','quickaccess':'native picker subset','keybindings':'native key dispatcher subset','preferences':'native settings subset','outline':'native symbol subset','markers':'native diagnostics subset','format':'reviewed provider formatting subset','codeActions':'reviewed native LSP subset','mergeEditor':'native conflict choice subset','scm':'native Git status/diff/writes subset','git':'native Git subset (no remote claim)','terminal':'native PTY/shell subset','terminalContrib':'partial terminal workflows','tasks':'reviewed task subset','debug':'reviewed DAP subset','extensions':'Open VSX and bounded local runtime subset','themes':'native theme subset','snippets':'native snippet subset','modernUI':'source-derived native layout subset','sash':'native split/panel subset','output':'limited native output panel','welcomeViews':'native welcome subset','welcomeGettingStarted':'native welcome subset','chat':'coding-agent workstream (not complete)','inlineChat':'coding-agent workstream (not complete)','chatWindow':'coding-agent workstream (not complete)','remoteCodingAgents':'coding-agent/remote open','mcp':'coding-agent integration open','inlineCompletions':'language-agent provider open','webview':'extension UI open','webviewPanel':'extension UI open','webviewView':'extension UI open','notebook':'notebook open','testing':'test service open','accessibility':'native accessibility audit open','localization':'localization open','userDataSync':'external service / open independent equivalent','authentication':'provider auth open','telemetry':'not enabled by default; independent opt-in only','update':'release signing/update open'}
    workbench=[dict(name=n,source=f'src/vs/workbench/contrib/{n}',status=known.get(n,'unmapped: inspect source and verify user workflow')) for n in tree(a.reference,r_rev,'src/vs/workbench/contrib')]
    editor_known={'find','gotoSymbol','hover','suggest','rename','format','codeAction','cursorUndo','multicursor','wordOperations','lineOperations','bracketMatching','comment','indentation','linesOperations','gotoError','parameterHints','inPlaceReplace','peekView','wordHighlighter','clipboard','folding'}
    editor=[dict(name=n,source=f'src/vs/editor/contrib/{n}',status=('partial/in-progress; verify actual owner focus and behavior' if n in editor_known else 'unmapped: inspect source and verify user workflow')) for n in tree(a.reference,r_rev,'src/vs/editor/contrib')]
    manifests=[]
    for name in tree(a.reference,r_rev,'extensions'):
        path=f'extensions/{name}/package.json'
        if 'package.json' not in git(a.reference,'ls-tree','--name-only',f'{r_rev}:extensions/{name}').splitlines(): continue
        x=json.loads(show(a.reference,r_rev,path))
        contribution=x.get('contributes',{}) or {}
        rows=contribution.get('commands',[]) or []
        if isinstance(rows,dict): rows=[rows]
        ids=sorted({o['command'] for o in rows if isinstance(o,dict) and isinstance(o.get('command'),str)})
        manifests.append({'folder':name,'source':path,'native_runtime_required':bool(x.get('main')),'browser_runtime_required':bool(x.get('browser')),'contribution_kinds':sorted(contribution),'declared_command_ids':ids,'status':'verify capability and runtime separately; metadata is not compatibility'})
    data={'schema':1,'fe_revision':f_rev,'reference_revision':r_rev,'limits':'Literal source candidates only; IDs can be dynamic, CSS and platform-specific menus vary; registered ID does not mean implemented behavior. Every row needs actual native test or explicit incompatible external service.','fe_command_ids':dict(sorted(acts.items())), 'fe_setting_keys':keys,'workbench_surfaces':workbench,'editor_contributions':editor,'builtin_extension_manifests':manifests,'candidate_commands':[dict(id=k,fe_registered=k in fe_ids,source=sorted(v)) for k,v in sorted(cmd.items())],'candidate_settings':[dict(key=k,fe_registered=k in keys,source=sorted(v)) for k,v in sorted(cfg.items())],'candidate_menus':[dict(id=k,source=sorted(v),status='manual compare menu items, context, focus, command behavior') for k,v in sorted(menu.items())]}
    print(json.dumps(data,indent=2,ensure_ascii=True))
if __name__=='__main__':main()
