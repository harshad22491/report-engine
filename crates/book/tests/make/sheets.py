"""What a person would see wrong on a sheet that was filled, or made from last month's: read from the XML itself."""
import collections
import datetime as dt
import re
import zipfile
import xml.etree.ElementTree as X

M = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
R = "{http://schemas.openxmlformats.org/officeDocument/2006/relationships}"
P = "{http://schemas.openxmlformats.org/package/2006/relationships}"
MONTHS = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"]


def cell(a):
    m = re.match(r"\$?([A-Z]+)\$?(\d+)$", a)
    n = 0
    for c in m[1]:
        n = n * 26 + ord(c) - 64
    return int(m[2]), n


def area(a):
    p = a.split(":")
    return (*cell(p[0]), *cell(p[-1]))


class Sheet:
    def __init__(self, x, strings):
        root = X.fromstring(x)
        self.cells, self.formulas, self.hidden, self.heights = {}, {}, set(), {}
        shared = {}
        for row in root.iter(M + "row"):
            r = int(row.get("r"))
            if row.get("hidden") in ("1", "true"):
                self.hidden.add(r)
            if row.get("ht"):
                self.heights[r] = float(row.get("ht"))
            for c in row.iter(M + "c"):
                at = cell(c.get("r"))
                f, v, i = c.find(M + "f"), c.find(M + "v"), c.find(M + "is")
                if f is not None:
                    if f.get("t") == "shared" and f.text:
                        shared[f.get("si")] = f.text
                    self.formulas[at] = f.text or shared.get(f.get("si"), "")
                t = c.get("t")
                if i is not None:
                    self.cells[at] = "".join(t.text or "" for t in i.iter(M + "t"))
                elif v is not None and v.text is not None:
                    self.cells[at] = strings[int(v.text)] if t == "s" else v.text if t in ("str", "e") else float(v.text)
        self.merges = [area(m.get("ref")) for m in root.iter(M + "mergeCell")]
        self.rules = [area(a) for t in ("conditionalFormatting", "dataValidation") for m in root.iter(M + t) for a in (m.get("sqref") or "").split()]
        self.rule_names = [(t, area(a)) for t in ("conditionalFormatting", "dataValidation") for m in root.iter(M + t) for a in (m.get("sqref") or "").split()]
        self.cells = {k: v for k, v in self.cells.items() if v != ""}

    def full(self):
        return self.cells.keys() | self.formulas.keys()


def read(path):
    z = zipfile.ZipFile(path)
    get = lambda n: z.read(n) if n in z.namelist() else None
    rels = {r.get("Id"): r.get("Target") for r in X.fromstring(get("xl/_rels/workbook.xml.rels")).iter(P + "Relationship")}
    s = get("xl/sharedStrings.xml")
    strings = ["".join(t.text or "" for t in i.iter(M + "t")) for i in X.fromstring(s).iter(M + "si")] if s else []
    wb = X.fromstring(get("xl/workbook.xml"))
    out = {}
    order = []
    for s in wb.iter(M + "sheet"):
        t = rels[s.get(R + "id")]
        t = t.lstrip("/") if t.startswith("/") else "xl/" + t
        order.append(s.get("name"))
        if "worksheets" in t:
            out[s.get("name")] = Sheet(get(t), strings)
    names = collections.defaultdict(dict)
    for n in wb.iter(M + "definedName"):
        i = n.get("localSheetId")
        if i is not None:
            names[order[int(i)]][n.get("name")] = n.text or ""
    return out, names


def hidden_values(s):
    """Values under a merged area: Excel does not show them, and drops them when the area is split."""
    out = []
    full = s.full()
    for m in s.merges:
        if (m[2] - m[0] + 1) * (m[3] - m[1] + 1) > 200_000:
            continue
        out += [(r, c) for r in range(m[0], m[2] + 1) for c in range(m[1], m[3] + 1) if (r, c) != (m[0], m[1]) and (r, c) in full]
    return out


def says(t):
    """Months a text names: (month, year or None)."""
    if not isinstance(t, str):
        return set()
    got = set()
    for m in re.finditer(r"(?<![a-z])(" + "|".join(f"{n}|{n[:3]}" for n in MONTHS) + r"|sept)(?![a-z])[\s,.'/-]*(\d{4}|\d{2}(?!\d))?", t.lower()):
        k = next(i for i, n in enumerate(MONTHS) if n[:3] == m[1][:3])
        got.add((k + 1, int(m[2]) % 100 if m[2] else None))
    for m in re.finditer(r"(?<!\d)\d{1,2}[/.-](\d{1,2})[/.-](\d{4}|\d{2})(?!\d)", t):
        if 1 <= int(m[1]) <= 12:
            got.add((int(m[1]), int(m[2]) % 100))
    return got


def total_rows(s, columns=None):
    """Rows that add up a stretch of a column."""
    out = set()
    for (r, c), f in s.formulas.items():
        for m in re.finditer(r"(?<![!'\w:$])\$?([A-Z]{1,3})\$?(\d+):\$?([A-Z]{1,3})\$?(\d+)", f):
            a = area(m[0].replace("$", ""))
            if a[1] == a[3] == c and (not columns or c in columns) and a[2] >= a[0] and a[0] < r and re.search(r"SUM|SUBTOTAL|COUNT|AVERAGE", f.upper()):
                out.add(r)
    return out


def blocks(rows):
    n, last = 0, None
    for r in sorted(rows):
        n += last is None or r > last + 2
        last = r
    return n


def number_text(t):
    """`13 rooms`, `Bills: 13`: the words around the one number, and the number."""
    m = re.fullmatch(r"(\D*)(\d{1,5})(\D*)", t) if isinstance(t, str) else None
    return (m[1] + "#" + m[3], int(m[2])) if m and re.search(r"[A-Za-z]", m[1] + m[3]) else None


def counts(s, rec):
    """Texts under a run of records with their number, and how many records stand over them."""
    runs = []
    for r in sorted(rec):
        if runs and r == runs[-1][1] + 1:
            runs[-1][1] = r
        else:
            runs.append([r, r])
    out = []
    for (r, c), t in s.cells.items():
        k = number_text(t)
        over = [x for x in runs if x[1] < r]
        if k and r not in rec and over and r - over[-1][1] <= 3:
            out.append(((r, c), k[0], k[1], over[-1][1] - over[-1][0] + 1))
    return out


def look(before, after, placed, month_sheets=None, columns=None):
    """before, after: paths. placed: {sheet: rows of the new records}. The first fault, or None."""
    a, an = read(before)
    b, bn = read(after)
    for n, s in b.items():
        old = set(hidden_values(a[n])) if n in a else set()
        bad = [x for x in hidden_values(s) if x not in old]
        if n in a and len(hidden_values(s)) <= len(old):
            bad = []
        if bad:
            return f"{n}: values under merged cells at {bad[:4]}"
        mine = placed.get(n, set())
        if mine & s.hidden:
            return f"{n}: new rows {sorted(mine & s.hidden)[:3]} are hidden"
    order = list(b)
    # a text that counts the records of its block goes on counting them
    if month_sheets:
        old = [x for n, rec in month_sheets.items() if n in a for x in counts(a[n], rec)]
        for n, s in b.items():
            rec = placed.get(n, set()) | (month_sheets.get(n, set()) if n in a else set())
            if not placed.get(n):
                continue
            for at, words, k, real in counts(s, rec):
                seen = [x for x in old if x[1] == words]
                if len(seen) >= 1 and sum(x[2] == x[3] for x in seen) * 10 >= len(seen) * 9 and k != real:
                    return f"{n}!{at}: says {words.replace('#', str(k))!r} over {real} records"
    for n in [n for n in b if n not in a]:
        s = b[n]
        # the sheet it was made from: the one most like it
        near = [m for m in order if m in a]
        texts = lambda q: {v for v in q.cells.values() if isinstance(v, str)}
        i = order.index(n)
        src = max(near, key=lambda m: (len(texts(a[m]) & texts(s)) > 0, -abs(order.index(m) - i)))
        o = a[src]
        mine = placed.get(n, set())
        if not mine:
            continue
        # texts that belong to last month: its own, and on none of its sisters
        sisters = [a[m] for m in near if m != src]
        others = set().union(*[texts(q) for q in sisters]) if sisters else set()
        plain = lambda t: re.sub(r"\d+", "#", t.lower())
        shapes = collections.defaultdict(set)
        for q in sisters:
            for t in texts(q):
                shapes[plain(t)].add(t)
        when = [says(src)] + [says(v) for (r, c), v in sorted(o.cells.items())[:12]]
        own = next((w for w in when if w), set())
        right = {at for at, _, k, real in counts(s, mine) if k == real}
        for (r, c), t in sorted(s.cells.items()):
            if (r, c) in right and not says(t):
                continue
            if r in mine or not isinstance(t, str) or t not in texts(o) or t in others:
                continue
            said = says(t)
            if own and any(x[0] == y[0] and None in (x[1], y[1]) or x == y for x in said for y in own):
                return f"{n}!{r},{c}: still says {t[:60]!r}"
            if re.search(r"\d", t) and shapes[plain(t)] - {t} and len(re.sub(r"[^a-z]", "", t.lower())) > 2:
                return f"{n}!{r},{c}: count or date of last month {t[:60]!r}"
        # numbers typed under the records of last month
        if month_sheets and src in month_sheets and mine:
            under = lambda q, rec: {v for (r, c), v in q.cells.items() if r > max(rec) and (r, c) not in q.formulas and isinstance(v, float)}
            stale = under(s, mine) & under(o, month_sheets[src])
            stale -= set().union(*[under(q, month_sheets[m]) for m, q in ((m, a[m]) for m in near if m != src and m in month_sheets)] or [set()])
            if stale and len(near) > 1:
                return f"{n}: numbers of last month {sorted(stale)[:3]} under the new rows"
        # totals: as many blocks of them behind the rows as last month's sheet has, and none between or before the rows
        t0, t1 = total_rows(o, columns), total_rows(s, columns)
        if month_sheets and src in month_sheets:
            rec = month_sheets[src]
            behind = blocks([r for r in t0 if r > max(rec)])
            now = blocks([r for r in t1 if r > max(mine)])
            if len(rec) and not [r for r in t0 if min(rec) < r < max(rec)]:
                # a total that was typed there may be a formula here
                foot = [r for (r, c), v in o.cells.items() if r > max(rec) and (r, c) not in o.formulas and isinstance(v, float)]
                if now != behind and not (foot and now <= behind + blocks(sorted(set(foot)))):
                    return f"{n}: {now} total blocks behind the rows, {behind} on {src}"
                among = [r for (r, c), v in o.cells.items() if min(rec) < r < max(rec) and r not in rec and isinstance(v, float)]
                if not among and [r for r in t1 if min(mine) <= r <= max(mine)]:
                    return f"{n}: a total between the new rows"
                gap0 = min([r for r in t0 if r > max(rec)], default=0) - max(rec)
                gap1 = min([r for r in t1 if r > max(mine)], default=0) - max(mine)
                if behind and gap1 > max(gap0, 1) + 1:
                    return f"{n}: the total stands {gap1} rows under the last row, {gap0} on {src}"
            # rules and drop-downs that reached every record reach the new ones
            for t, x in o.rule_names:
                if columns and (x[3] < min(columns) or x[1] > max(columns)):
                    continue
                if x[0] <= min(rec) and x[2] >= max(rec):
                    if not any(u == t and y[1] == x[1] and y[3] == x[3] and y[0] <= min(mine) and y[2] >= max(mine) for u, y in s.rule_names):
                        return f"{n}: {t} of columns {x[1]} to {x[3]} does not reach the new rows"
            h0 = collections.Counter(o.heights.get(r) for r in rec)
            for r in mine:
                if o.heights and s.heights.get(r) not in h0:
                    return f"{n}: row {r} has the height {s.heights.get(r)} of another kind of row"
        for k, v in an.get(src, {}).items():
            if k not in bn.get(n, {}):
                return f"{n}: the name {k} is missing"
            if k == "_xlnm.Print_Area":
                w = area(re.sub(r"\$", "", v.rsplit("!", 1)[1].split(",")[0]))
                y = area(re.sub(r"\$", "", bn[n][k].rsplit("!", 1)[1].split(",")[0]))
                if w[2] >= max(r for r, _ in o.full()) and y[2] < max(r for r, _ in s.full()):
                    return f"{n}: the print area ends at row {y[2]}"
        # nothing of last month's long list is left under the new, short one
        end0, end1 = max(r for r, _ in o.full()), max(r for r, _ in s.full())
        far = [m for m in s.merges if m[0] > end1 + 3]
        if far and not [m for m in o.merges if m[0] > end0 + 3]:
            return f"{n}: merged cells {far[:2]} stand under the list"
    return None
