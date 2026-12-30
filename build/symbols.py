#!/usr/bin/env python3
# Keeps the list of Windows calls in package.blood in step with src/win/calls.blood.
# Run it after adding a call there: python3 build/symbols.py
import os, re
os.chdir(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
t=open('src/win/calls.blood').read()
syms=sorted(set(re.findall(r'= "([A-Za-z_][A-Za-z0-9_]*)"$',t,re.M)))
p='package.blood'
s=open(p).read()
lines=[];cur='            '
for x in ['@indirect','lm_*']+syms:
    w=f'"{x}", '
    if len(cur)+len(w)>150: lines.append(cur.rstrip());cur='            '
    cur+=w
lines.append(cur.rstrip())
libs=["user32","gdi32","kernel32","shell32","comdlg32","advapi32","ole32","dwmapi","avrt"]
s=re.sub(r'symbols: \[.*?\n?\s*\]',lambda m:'symbols: [\n'+'\n'.join(lines)+'\n        ]',s,count=1,flags=re.S)
s=re.sub(r'windows: Link \{[^}]*\}','windows: Link { libs: ['+', '.join(f'"{l}"' for l in libs)+'], ld_flags: ["-Wl,/SUBSYSTEM:WINDOWS"] }',s)
open(p,'w').write(s)
