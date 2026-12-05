"""Check that the PDF and the site show the numbers numbers.lua gave.

    python3 checknumbers.py <numbers.json> <unit.aux> <page.md>

For the PDF, LaTeX's own record: each \\newlabel{id}{{number}...} in the .aux
must carry the number of the id's label. For the site, the page: next to each
id the label (or, for a heading, its number) must be printed. Any difference
fails.
"""

import json
import re
import sys
from pathlib import Path

numbers = json.loads(Path(sys.argv[1]).read_text())
aux = Path(sys.argv[2]).read_text()
page = Path(sys.argv[3]).read_text()

problems = []
pdf = dict(re.findall(r"\\newlabel\{([^}]*)\}\{\{([^}]*)\}", aux))
for ident, label in sorted(numbers.items()):
    number = label.split(" ", 1)[1]
    if pdf.get(ident) != number:
        problems.append(f"PDF: {ident} is {pdf.get(ident)!r}, numbers.lua gave {number!r}")
    heading = re.search(r"^#+ " + re.escape(number) + r" .*\{#" + re.escape(ident) + r"\}$", page, re.M)
    element = re.search(r'id="' + re.escape(ident) + r'"[^\n]*(?:\n[^\n]*){0,3}?' + re.escape(label), page)
    if not (heading or element):
        problems.append(f"site: {ident} does not show {label!r}")

for p in problems:
    print(p)
if problems:
    sys.exit(f"checknumbers: {len(problems)} difference(s)")
print(f"checknumbers: {len(numbers)} labels, the same in the PDF and on the site")
