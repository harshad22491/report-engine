"""python3 sound.py books...: what makes Excel call a file damaged, although other programs open it."""
import re
import sys
import zipfile
import xml.etree.ElementTree as X
from posixpath import dirname, join, normpath

M = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
ORDER = "sheetPr dimension sheetViews sheetFormatPr cols sheetData sheetCalcPr sheetProtection protectedRanges scenarios autoFilter sortState dataConsolidate customSheetViews mergeCells phoneticPr conditionalFormatting dataValidations hyperlinks printOptions pageMargins pageSetup headerFooter rowBreaks colBreaks customProperties cellWatches ignoredErrors smartTags drawing legacyDrawing legacyDrawingHF drawingHF picture oleObjects controls webPublishItems tableParts extLst".split()


def col(s):
    n = 0
    for c in s:
        n = n * 26 + ord(c) - 64
    return n


def cell(a):
    m = re.match(r"\$?([A-Z]+)\$?(\d+)$", a)
    return int(m[2]), col(m[1])


def area(a):
    p = a.split(":")
    return (*cell(p[0]), *cell(p[-1]))


def problems(path):
    out = []
    z = zipfile.ZipFile(path)
    names = z.namelist()
    if len(set(names)) != len(names):
        out.append("a part twice")
    tree = {}
    for n in names:
        if n.endswith((".xml", ".rels", ".vml")):
            try:
                tree[n] = X.fromstring(z.read(n))
            except X.ParseError as e:
                out.append(f"{n}: {e}")
    types = tree["[Content_Types].xml"]
    over = [t.get("PartName").lstrip("/") for t in types if t.tag.endswith("Override")]
    ext = {t.get("Extension").lower() for t in types if t.tag.endswith("Default")}
    out += [f"type for missing {o}" for o in over if o not in names]
    out += [f"no type for {n}" for n in names if n not in over and n.rsplit(".", 1)[-1].lower() not in ext and n != "[Content_Types].xml"]
    if len(over) != len(set(over)):
        out.append("a type twice")
    rels = {}
    for n in names:
        if not n.endswith(".rels"):
            continue
        owner = join(dirname(dirname(n)), n.rsplit("/", 1)[-1][:-5])
        ids = {}
        for r in tree[n]:
            if r.get("Id") in ids:
                out.append(f"{n}: id twice")
            ids[r.get("Id")] = r
            t = r.get("Target")
            if r.get("TargetMode") != "External":
                t = t.lstrip("/") if t.startswith("/") else normpath(join(dirname(owner), t))
                if t not in names:
                    out.append(f"{n}: {t} is missing")
        rels[owner] = ids
    book = tree["xl/workbook.xml"]
    sheets = book.findall(f"{M}sheets/{M}sheet")
    for a in ("name", "sheetId", R + "id"):
        v = [s.get(a).lower() for s in sheets]
        if len(set(v)) != len(v):
            out.append(f"{a} twice")
    out += [f"name {s.get('name')} too long" for s in sheets if len(s.get("name")) > 31]
    seen = set()
    for d in book.iter(M + "definedName"):
        k = (d.get("name").lower(), d.get("localSheetId"))
        if k in seen or k[1] and int(k[1]) >= len(sheets):
            out.append(f"name {k}")
        seen.add(k)
    styles = tree.get("xl/styles.xml")
    x = styles.find(M + "cellXfs") if styles is not None else []
    if len(x) and x.get("count") and int(x.get("count")) != len(x):
        out.append("count of styles")
    shared = len(tree["xl/sharedStrings.xml"].findall(M + "si")) if "xl/sharedStrings.xml" in tree else 0
    ids, labels = [], []
    for n in names:
        if not re.match(r"xl/worksheets/[^/]+\.xml$", n):
            continue
        t = tree[n]
        kids = [k.tag.replace(M, "") for k in t if k.tag.startswith(M)]
        at = [ORDER.index(k) for k in kids if k in ORDER]
        if at != sorted(at):
            out.append(f"{n}: order {kids}")
        last, head, groups, uses = 0, {}, set(), set()
        for r in t.find(M + "sheetData"):
            i = int(r.get("r", last + 1))
            if i <= last:
                out.append(f"{n}: row {i} after {last}")
            last, c0 = i, 0
            for c in r:
                rr, cc = cell(c.get("r"))
                if rr != i or cc <= c0 or cc > 16384 or rr > 1048576:
                    out.append(f"{n}: cell {c.get('r')} in row {i}")
                c0 = cc
                if int(c.get("s", 0)) >= max(len(x), 1):
                    out.append(f"{n}: style of {c.get('r')}")
                v = c.find(M + "v")
                if c.get("t") == "s" and (v is None or int(v.text) >= shared):
                    out.append(f"{n}: text of {c.get('r')}")
                if c.get("t") is None and v is not None and v.text:
                    float(v.text)
                f = c.find(M + "f")
                if f is not None and f.get("t") == "shared":
                    (groups if f.get("ref") else uses).add(f.get("si"))
                    if f.text and "#REF!" in f.text:
                        out.append(f"{n}: #REF! in {c.get('r')}")
                elif f is not None and not f.text and f.get("t") != "array":
                    out.append(f"{n}: empty formula in {c.get('r')}")
        if uses - groups:
            out.append(f"{n}: shared formula without its first cell")
        wide = 0
        for c in t.iter(M + "col"):
            if int(c.get("min")) <= wide or int(c.get("max")) < int(c.get("min")):
                out.append(f"{n}: widths {c.attrib}")
            wide = int(c.get("max"))
        ms = [area(m.get("ref")) for m in t.iter(M + "mergeCell")]
        cells = set()
        for m in ms:
            if (m[2] - m[0] + 1) * (m[3] - m[1] + 1) > 200000:
                continue
            own = {(r, c) for r in range(m[0], m[2] + 1) for c in range(m[1], m[3] + 1)}
            if own & cells or len(own) < 2:
                out.append(f"{n}: merged area {m}")
            cells |= own
        used = [e.get(R + "id") for e in t.iter() if e.get(R + "id")]
        out += [f"{n}: relation {i}" for i in used if i not in rels.get(n, {})]
        for i, r in rels.get(n, {}).items():
            if r.get("Type").endswith("/table"):
                if i not in used:
                    out.append(f"{n}: table not listed")
                p = r.get("Target")
                p = p.lstrip("/") if p.startswith("/") else normpath(join(dirname(n), p))
                b = tree[p]
                ids.append(b.get("id"))
                labels.append(b.get("displayName").lower())
                a = area(b.get("ref"))
                cs = b.find(M + "tableColumns")
                if len(cs) != a[3] - a[1] + 1 or a[2] <= a[0]:
                    out.append(f"{p}: {b.get('ref')} with {len(cs)} columns")
                f = b.find(M + "autoFilter")
                if f is not None and area(f.get("ref"))[1::2] != a[1::2]:
                    out.append(f"{p}: filter {f.get('ref')}")
    if len(set(ids)) != len(ids) or len(set(labels)) != len(labels):
        out.append("a table twice")
    return out


if __name__ == "__main__":
    n = bad = 0
    for p in sys.argv[1:]:
        n += 1
        try:
            e = problems(p)
        except Exception as x:
            e = [repr(x)]
        if e:
            bad += 1
            print(p.rsplit("/", 1)[-1], e[:4])
    print(f"{n - bad}/{n} sound")
