"""Fail when a built MkDocs site would load anything from a third party.

    python3 check-requests.py <site-dir>

Looks at what a browser fetches without a click: src= and href= of script,
img, link (except rel="canonical", which names the page and loads nothing),
iframe, source, video, audio and object in every HTML file, and url(...) and
@import in every CSS file. A link a reader follows (<a href>) is not a request.
"""

import re
import sys
from pathlib import Path

site = Path(sys.argv[1])
external = re.compile(r"^(?:https?:)?//")
tag = re.compile(r"<(script|img|link|iframe|source|video|audio|object)\b([^>]*)>", re.I)
attr = re.compile(r'\b(src|href|data)\s*=\s*"([^"]*)"', re.I)
css_url = re.compile(r"""(?:url\(\s*['"]?|@import\s+['"])([^'")\s]+)""", re.I)

found = []
for page in site.rglob("*.html"):
    for name, attrs in tag.findall(page.read_text(errors="replace")):
        if name.lower() == "link" and re.search(r'rel="canonical"', attrs):
            continue
        for _, value in attr.findall(attrs):
            if external.match(value):
                found.append(f"{page.relative_to(site)}: <{name}> loads {value}")
for sheet in site.rglob("*.css"):
    for value in css_url.findall(sheet.read_text(errors="replace")):
        if external.match(value):
            found.append(f"{sheet.relative_to(site)}: loads {value}")

for f in sorted(set(found)):
    print(f)
if found:
    sys.exit(f"check-requests: {len(set(found))} request(s) to a third party")
print("check-requests: the site loads nothing from a third party")
