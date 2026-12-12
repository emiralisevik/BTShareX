"""Collects every translatable UI string into lang/_strings.json (English source list).
Run from the crate root: python tools/extract_strings.py"""
import glob
import json
import re

strings = set()
call = re.compile(r'\b(?:t|tf|t_dyn)\(\s*"((?:[^"\\]|\\.)*)"')
for f in glob.glob("src/**/*.rs", recursive=True):
    src = open(f, encoding="utf-8").read()
    for m in call.finditer(src):
        strings.add(m.group(1).replace('\\"', '"'))

cfg = open("src/config.rs", encoding="utf-8").read()
for block in re.findall(r"enum_all!\(\w+ \{(.*?)\}\);", cfg, re.S):
    for m in re.finditer(r'=>\s*"((?:[^"\\]|\\.)*)"', block):
        strings.add(m.group(1).replace('\\"', '"'))

names = open("src/namepattern.rs", encoding="utf-8").read()
for m in re.finditer(r'\("%[^"]*",\s*"([^"]+)"\)', names):
    strings.add(m.group(1))

ov = open("src/app/overlay.rs", encoding="utf-8").read()
for m in re.finditer(r'Mode::\w+(?:\(_\))? => "([^"]+)"', ov):
    strings.add(m.group(1))
for m in re.finditer(r'\((?:DrawTool|QuickAction)::\w+, Ic::\w+, "([^"]+)"\)', ov):
    strings.add(m.group(1))

out = sorted(s for s in strings if s.strip())
json.dump(out, open("lang/_strings.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
print(len(out), "strings,", sum(len(s) for s in out), "characters")
