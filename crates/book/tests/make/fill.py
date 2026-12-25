"""python3 fill.py <folder of books> <program folder> <out folder> [-v]: fills every list of every book and checks the copies.

The checks use openpyxl and LibreOffice, not only our own reader:
1. every old record is still there and every new one can be read back;
2. the file opens in openpyxl, and in LibreOffice without a new error value;
3. a SUM that reached the last old row reaches the new rows;
4. cells of other sheets, and of the same sheet outside the list, still hold what they held;
5. a new sheet has its own merged cells, totals, rules and titles, and nothing of last month (sheets.py).
"""
import collections
import copy
import datetime as dt
import glob
import json
import multiprocessing
import os
import re
import subprocess
import sys
import warnings
import zipfile

import openpyxl

import sheets
from score import val
from sound import problems

warnings.simplefilter("ignore")
folder, programs, out = sys.argv[1:4]
verbose = "-v" in sys.argv
os.makedirs(out, exist_ok=True)
env = dict(os.environ)


def regions(path):
    r = subprocess.run([f"{programs}/regions", "--json", path], capture_output=True, text=True)
    return json.loads(r.stdout)


def bump(v, i, day=True):
    """A value a little different from the one before."""
    if not isinstance(v, dict):
        return v
    (k, x), = v.items()
    if k == "Int":
        return {k: x + i}
    if k == "Num":
        return {k: round(x + i, 2)}
    if k in ("Date", "DateTime") and day:
        d = dt.datetime.fromisoformat(x) + dt.timedelta(days=i)
        return {k: d.isoformat()[:10] if k == "Date" else d.isoformat()}
    return v


def serial(region, i):
    v = [r["cells"][i]["value"] for r in region["rows"]]
    v = [x["Int"] for x in v if isinstance(x, dict) and "Int" in x]
    f = region["fields"][i]["heading"].lower()
    return bool(re.match(r"(s(r|l)?\.? ?(no)?\b|no\b|#)", f)) and len(v) > 0


def blank(rec):
    return {"cells": [{"value": copy.deepcopy(c["value"]), "at": "", "formula": False} for c in rec["cells"]]}


def next_month(s):
    d = dt.date.fromisoformat(s[:10])
    return dt.date(d.year + d.month // 12, d.month % 12 + 1, min(d.day, 28))


DAILY = {}
KEEP = []


def plans(region):
    """(name, new records) to try on a region."""
    f = region["fields"]
    der = [i for i, x in enumerate(f) if x["derived"]]
    own = [i for i in range(len(f)) if i not in der]
    rows = region["rows"]
    if not rows:
        return
    cross = isinstance(region["layout"], dict)
    skip = {i for i in own if f[i].get("formula") or serial(region, i)}
    dated = [i for i in own if isinstance(rows[-1]["cells"][i]["value"], dict) and "Date" in rows[-1]["cells"][i]["value"]]

    def clone(rec, i, day=True):
        n = blank(rec)
        for k, c in enumerate(n["cells"]):
            if k in skip:
                c["value"] = "Null"
            elif k in own:
                c["value"] = bump(c["value"], i, day)
        return n

    if not cross:
        yield "more", [clone(rows[-1], i, not der) for i in (1, 2, 3)]
        # the fields that a line over each block fills, and the next block
        line = [i for i in der if f[i]["heading"] not in ("Month", "Sheet month", "Week", "Year")]
        kinds = {str([r["cells"][i]["value"] for i in line]) for r in rows}
        per = [i for i in der if i not in line]
        if line and len(kinds) > 1 and all(r["cells"][i]["value"] != "Null" for r in rows for i in line):
            names = [i for i in line if "Text" in rows[-1]["cells"][i]["value"]]
            days = [i for i in line if i not in names]
            top = max([r["cells"][days[0]]["value"]["Date"] for r in rows]) if days else None

            def block(month):
                new = [clone(rows[-1], i, False) for i in (1, 2, 3)]
                now = dt.date.fromisoformat(top) + dt.timedelta(days=1) if top else None
                if month and per:
                    now = next_month(max(r["cells"][per[0]]["value"]["Date"] for r in rows)).replace(day=1)
                for k, n in enumerate(new):
                    for i in names:
                        t = n["cells"][i]["value"]["Text"]
                        n["cells"][i]["value"] = {"Text": re.sub(r"\d+$", "", t) + "77" if re.search(r"\d$", t) else "Zenith Traders"}
                    for i in days:
                        # two blocks at once
                        n["cells"][i]["value"] = {"Date": (now + dt.timedelta(days=k // 2)).isoformat()}
                    for i in per:
                        if now:
                            n["cells"][i]["value"] = {"Date": now.replace(day=1).isoformat()}
                return new

            yield "block", block(False)
            if per and region["layout"] == "SheetPerPeriod":
                yield "blockmonth", block(True)
            return
        if der and region["layout"] == "SheetPerPeriod":
            p = der[-1]
            v = [r["cells"][p]["value"] for r in rows]
            if all(isinstance(x, dict) and "Date" in x for x in v):
                last = max(x["Date"] for x in v)
                step = f[p]["heading"]
                a = dt.date.fromisoformat(last)
                on = sorted({dt.date.fromisoformat(x["Date"]) for x in v})
                # `Mar-Apr`, `May-Jun`: two months on a sheet
                two = "onth" in step and len(on) > 2 and all((b.month - a.month) % 12 == 2 for a, b in zip(on, on[1:]))
                last = next_month(last).isoformat() if two else last
                to = next_month(last) if "onth" in step else a + dt.timedelta(days=7 if "eek" in step else 1) if "ear" not in step else dt.date(a.year + 1, a.month, a.day)
                new = [clone(rows[-1], i, False) for i in (1, 2, 3)]
                for n in new:
                    n["cells"][p]["value"] = {"Date": to.isoformat()}
                    for d in dated:
                        o = dt.date.fromisoformat(n["cells"][d]["value"]["Date"])
                        n["cells"][d]["value"]["Date"] = (to.replace(day=min(o.day, 28)) if "onth" in step else to).isoformat()
                yield "next", new
                # a whole month, day by day
                if "onth" in step and dated:
                    more = []
                    for k in range(12):
                        n = clone(rows[-1 - k % min(len(rows), 7)], k + 1, False)
                        n["cells"][p]["value"] = {"Date": to.replace(day=1).isoformat()}
                        for d in dated:
                            n["cells"][d]["value"] = {"Date": to.replace(day=1 + k // 3).isoformat()}
                        more.append(n)
                    DAILY[id(more)] = f[dated[0]]["heading"]
                    KEEP.append(more)
                    yield "monthdays", more
        return
    # the day is a column of its own when other sheets of the list are plain lines
    sheet = [i for i in der if f[i]["heading"] in ("Month", "Sheet")]
    key = next((i for i in der if i not in sheet), None)
    own_day = key is None or f[key]["heading"] == "Group"
    if own_day:
        key = next(iter(dated), key)
    if key is None:
        return
    word = lambda i: any(isinstance(r["cells"][i]["value"], dict) and "Text" in r["cells"][i]["value"] for r in rows)
    if own_day:
        entity = [i for i in range(len(f)) if i != key and i not in sheet and word(i)]
        # a capacity: the same on every line of a name
        said = lambda r, i: json.dumps(r["cells"][i]["value"])
        fixed = lambda i: len({(tuple(said(r, e) for e in entity), said(r, i)) for r in rows if said(r, i) != '"Null"'}) <= len({tuple(said(r, e) for e in entity) for r in rows})
        measure = [i for i in own if i != key and i not in entity]
        entity += [i for i in measure if fixed(i)]
        measure = [i for i in measure if i not in entity]
    else:
        measure = [i for i in own if i > key]
        entity = [i for i in own if i < key]
    v = [r["cells"][key]["value"] for r in rows]
    if not all(isinstance(x, dict) and "Date" in x for x in v):
        return
    days = sorted({x["Date"] for x in v})
    last = days[-1]
    of = [r for r in rows if r["cells"][key]["value"]["Date"] == last]
    a = dt.date.fromisoformat(last)
    gap = min((dt.date.fromisoformat(y) - dt.date.fromisoformat(x)).days for x, y in zip(days, days[1:])) if len(days) > 1 else 1

    def on(recs, day):
        new = []
        for r in recs:
            n = blank(r)
            n["cells"][key]["value"] = {"Date": day.isoformat()}
            for i in sheet:
                if f[i]["heading"] == "Month":
                    n["cells"][i]["value"] = {"Date": day.replace(day=1).isoformat()}
                else:
                    n["cells"][i]["value"] = copy.deepcopy(r["cells"][i]["value"])
            for m in measure:
                c = n["cells"][m]
                c["value"] = "Null" if f[m].get("formula") else bump(c["value"], 1)
            new.append(n)
        return new

    months = "onth" in f[key]["heading"]
    yield "nextday", on(of, next_month(last) if months else a + dt.timedelta(days=gap))
    if not months:
        far = next_month(last).replace(day=3)
        yield "nextmonth", on(of, far)
        more = [n for k in range(4) for n in on(of, next_month(last).replace(day=1 + k))]
        DAILY[id(more)] = f[key]["heading"]
        KEEP.append(more)
        yield "monthdays", more
    who = [i for i in entity if i not in skip and any(isinstance(r["cells"][i]["value"], dict) and "Text" in r["cells"][i]["value"] for r in of)]
    if who:
        n = on(of[-1:], a)
        for i in who:
            t = n[0]["cells"][i]["value"]
            if isinstance(t, dict) and "Text" in t:
                t["Text"] = "Z" + t["Text"][1:] + "9"
        for i in entity:
            if i not in who and i not in der:
                n[0]["cells"][i]["value"] = "Null"
        yield "entity", n


def rows_of(region, order=None):
    return [tuple(val(c["value"]) for c in r["cells"]) for r in region["rows"]]


def close(a, b):
    if isinstance(a, float) and isinstance(b, float):
        return abs(a - b) < 1e-6 * max(1, abs(a))
    return a == b


def sums(path):
    """Every SUM range by sheet: (sheet, cell row, column, first, last)."""
    wb = openpyxl.load_workbook(path)
    got = []
    for ws in wb.worksheets:
        for row in ws.iter_rows():
            for c in row:
                if isinstance(c.value, str) and c.value.startswith("="):
                    for m in re.finditer(r"(?<![!'\w])\$?([A-Z]{1,3})\$?(\d+):\$?([A-Z]{1,3})\$?(\d+)", c.value):
                        if m[1] == m[3]:
                            got.append((ws.title, c.row, c.column_letter, m[1], int(m[2]), int(m[4])))
    return got


def typed_sum(ws, at):
    """A number typed under numbers of which it is the sum."""
    m = re.match(r"([A-Z]+)(\d+)", at)
    total, r = 0, int(m[2]) - 1
    while r > 0:
        v = ws[f"{m[1]}{r}"].value
        total += v if isinstance(v, (int, float)) else 0
        if total and abs(total - ws[at].value) < 0.01:
            return True
        r -= 1
    return False


def kept(a, b, changed):
    """Typed cells: the same everywhere on other sheets, and none lost on the sheet that was filled."""
    first = a
    a, b = openpyxl.load_workbook(a), openpyxl.load_workbook(b)
    shown = openpyxl.load_workbook(first, data_only=True)
    typed = lambda ws: {c.coordinate: c.value for r in ws.iter_rows() for c in r if c.value is not None and c.data_type != "f"}
    for ws in a.worksheets:
        if ws.title not in b.sheetnames:
            return f"sheet {ws.title} is gone"
        x, y = typed(ws), typed(b[ws.title])
        if ws.title not in changed:
            if x != y:
                return f"{ws.title} changed: {[(k, x.get(k), y.get(k)) for k in {**x, **y} if x.get(k) != y.get(k)][:3]}"
        else:
            # a count or a total typed under the records may say its new number
            free = lambda v: sheets.number_text(v)[0] if sheets.number_text(v) else str(v)
            left = collections.Counter(map(free, x.values())) - collections.Counter(map(free, y.values()))
            gone = {free(v) for k, v in x.items() if y.get(k) != v and isinstance(v, (int, float)) and typed_sum(shown[ws.title], k)}
            left = {k: n for k, n in left.items() if k not in gone}
            if left:
                return f"lost on {ws.title}: {list(left.items())[:3]}"
        widths = lambda w: {k: d.width for k, d in w.column_dimensions.items()}
        if ws.title not in changed and widths(ws) != widths(b[ws.title]):
            return f"widths of {ws.title} changed"
    return None


def place(at):
    s, a = at.rsplit("!", 1)
    m = re.match(r"([A-Z]+)(\d+)", a)
    return s.strip("'").replace("''", "'"), m[1], int(m[2])


def saved_sums(path, to):
    """The saved result of every plain SUM is the sum of what is saved above it: a preview does not calculate."""
    def off(p):
        f, v = openpyxl.load_workbook(p), openpyxl.load_workbook(p, data_only=True)
        out = []
        for ws in f.worksheets:
            for row in ws.iter_rows():
                for c in row:
                    m = re.fullmatch(r"=SUM\((\$?[A-Z]+\$?\d+:\$?[A-Z]+\$?\d+)\)", c.value) if isinstance(c.value, str) else None
                    if m:
                        x = [y.value for r in v[ws.title][m[1].replace("$", "")] for y in r]
                        want, got = sum(y for y in x if isinstance(y, (int, float)) and not isinstance(y, bool)), v[ws.title][c.coordinate].value
                        if got is None or isinstance(got, (int, float)) and abs(got - want) > 1e-6 * max(1, abs(want)):
                            out.append(f"{ws.title}!{c.coordinate} shows {got}, not {want}")
        return out

    bad = off(to)
    return bad[0] if len(bad) > len(off(path)) else None


def check(path, old, name, new, n):
    region = dict(old, rows=new)
    base = os.path.splitext(os.path.basename(path))[0]
    j = f"{out}/{base}.{n}.{name}.json"
    to = f"{out}/{base}.{n}.{name}.xlsx"
    if os.path.exists(to):
        os.remove(to)
    parts = [new]
    if name.endswith("days"):
        # one day after the other, as the app does it
        k = next(i for i, x in enumerate(old["fields"]) if x["heading"] == DAILY[id(new)])
        by_day = collections.defaultdict(list)
        for x in new:
            by_day[str(x["cells"][k]["value"])].append(x)
        parts = list(by_day.values())
    at = path
    for i, part in enumerate(parts):
        json.dump(dict(region, rows=part), open(j, "w"))
        r = subprocess.run([f"{programs}/fill", at, j, to], capture_output=True, text=True)
        if r.returncode:
            break
        at = f"{out}/{base}.{n}.{name}.step"
        if i + 1 < len(parts):
            os.replace(to, at)
    if at != path and os.path.exists(at):
        os.remove(at)
    json.dump(region, open(j, "w"))
    if r.returncode:
        return "refused: " + (r.stdout + r.stderr)[-300:].strip(), None
    try:
        wrong = problems(to)
        if wrong:
            return f"damaged: {wrong[:3]}", None
        z = zipfile.ZipFile(to)
        if any(b"#REF!" in z.read(n) for n in z.namelist()):
            return "a formula lost its cells (#REF!)", None
        openpyxl.load_workbook(to)
    except Exception as e:
        return f"openpyxl: {e!r}", None
    try:
        # the copy keeps the name of the book, which may say the year
        where = f"{out}/as/{n}{name}"
        os.makedirs(where, exist_ok=True)
        as_name = f"{where}/{base}.xlsx"
        with open(to, "rb") as a, open(as_name, "wb") as b:
            b.write(a.read())
        after = regions(as_name)
    except Exception as e:
        return f"read back: {e!r}", None
    names = [f["heading"] for f in old["fields"]]
    best, why = None, "list not found"
    for g in after:
        plain = lambda n: re.sub(r"[\W_]+", " ", n.lower()).strip()
        have = [next((n for n in names if plain(n) == plain(f["heading"])), f["heading"]) for f in g["fields"]]
        if len(have) == len(names) and old['layout'] == 'SheetPerPeriod' and not all(h in have for h in names):
            have = names
        if not all(h in have for h in names):
            why = f"headings now {have}" if best is None else why
            continue
        at = [have.index(h) for h in names]
        got = [tuple(val(r["cells"][i]["value"]) for i in at) for r in g["rows"]]
        want = [tuple(val(c["value"]) for c in r["cells"]) for r in new]
        filled = [i for i, r in enumerate(g["rows"])]
        left = collections.Counter(rows_of(old))
        extra = []
        for i, r in zip(filled, got):
            if left[r] > 0:
                left[r] -= 1
            else:
                extra.append((i, r))
        lost = sum(left.values())
        missing = []
        placed = []
        for w in want:
            hit = next((k for k, (i, r) in enumerate(extra) if all(b is None or close(a, b) for a, b in zip(r, w))), None)
            if hit is None:
                missing.append(w)
            else:
                placed.append(extra.pop(hit)[0])
        ok = not lost and not missing and not extra
        text = f"lost {lost} {[k for k, c in left.items() if c > 0][:1]} missing {len(missing)}/{len(want)} {missing[:1]} extra {len(extra)} {[r for _, r in extra][:1]}"
        if best is None or ok:
            best, why = (g, placed), None if ok else text
        if ok:
            break
    if why:
        return why, to
    g, placed = best
    # formulas go on in the new rows
    at = [f["heading"] for f in g["fields"]]
    for i, f in enumerate(old["fields"]):
        if f.get("formula") and f["formula"][1] > 0.9 and f["heading"] in at:
            if old["rows"] and not old["rows"][-1]["cells"][i]["at"]:
                # the newest sheet has no such column any more
                continue
            k = at.index(f["heading"])
            if not all(g["rows"][r]["cells"][k]["formula"] for r in placed):
                return f"no formula in {f['heading']} of a new row", to
    changed = {place(c["at"])[0] for i in placed for c in g["rows"][i]["cells"] if c["at"]}
    why = kept(path, to, changed)
    if why:
        return why, to
    why = saved_sums(path, to)
    if why:
        return why, to
    rows_at = lambda cells: [place(c["at"]) for r in cells for c in r["cells"] if c["at"]]
    where, was_at = collections.defaultdict(set), collections.defaultdict(set)
    for s, _, r in rows_at(g["rows"][i] for i in placed):
        where[s].add(r)
    for s, _, r in rows_at(old["rows"]):
        was_at[s].add(r)
    columns = {openpyxl.utils.column_index_from_string(c) for _, c, _ in rows_at(old["rows"])}
    why = sheets.look(path, to, where, None if isinstance(old["layout"], dict) else was_at, columns)
    if why:
        return why, to
    # totals
    by = collections.defaultdict(list)
    for i in placed:
        for c in g["rows"][i]["cells"]:
            if c["at"]:
                s, col, row = place(c["at"])
                by[s, col].append(row)
    olds = collections.defaultdict(list)
    for r in old["rows"]:
        for c in r["cells"]:
            if c["at"]:
                s, col, row = place(c["at"])
                olds[s, col].append(row)
    was = {(s, col, a) for s, r, _, col, a, b in sums(path) if olds.get((s, col)) and b == max(olds[s, col]) and r > b and a <= min(olds[s, col]) + 1}
    now = sums(to)
    if name in ("more", "entity"):
        for s, col, a in was:
            if by.get((s, col)) and not any(s == s2 and col == c2 and a2 == a and b2 >= max(by[s, col]) for s2, _, _, c2, a2, b2 in now):
                return f"total of {s}!{col} from {a} does not reach row {max(by[s, col])}", to
    else:
        # the total right under new rows adds up all of them, on a new sheet and in a new block
        for (s, col), rows in by.items():
            rows = sorted(rows)
            for i, end in enumerate(rows):
                if i + 1 < len(rows) and rows[i + 1] == end + 1:
                    continue
                k = i
                while k and rows[k - 1] == rows[k] - 1:
                    k -= 1
                under = sorted((r, a, b) for s2, r, c, c2, a, b in now if s2 == s and c == c2 == col and r > end)
                if under and under[0][0] <= end + 6 and not under[0][1] <= rows[k] <= end <= under[0][2]:
                    return f"total in {s}!{col}{under[0][0]} adds up {under[0][1:]}, not rows {rows[k]} to {end}", to
    return None, to


def book(path):
    got = []
    for n, region in enumerate(regions(path)):
        for name, new in plans(region):
            why, to = check(path, region, name, new, n)
            got.append((os.path.basename(path), region["id"], name, why, to, path))
    return got


with multiprocessing.Pool(3) as pool:
    results = [r for g in pool.map(book, sorted(glob.glob(f"{folder}/*.xlsx")), 4) for r in g]

# LibreOffice: every copy opens, and no formula turns into an error
made = [r for r in results if r[4]]
calc = f"{out}/calc"
os.makedirs(calc, exist_ok=True)
for f in glob.glob(f"{calc}/*.xlsx"):
    os.remove(f)


def bare(path, to):
    """A copy without stored results, so that LibreOffice has to work out every formula."""
    a = zipfile.ZipFile(path)
    with zipfile.ZipFile(to, "w", zipfile.ZIP_DEFLATED) as b:
        for n in a.namelist():
            d = a.read(n)
            if n.startswith("xl/worksheets/sheet"):
                d = re.sub(rb"(</f>|<f[^>]*/>)<v>[^<]*</v>", rb"\1", d)
                d = re.sub(rb"(<c [^>]*?) t=\"(str|e|b)\"([^>]*><f)", rb"\1\3", d)
            b.writestr(n, d)
    return to


def convert(paths, to):
    os.makedirs(to, exist_ok=True)
    os.makedirs(to + "/in", exist_ok=True)
    paths = [bare(p, f"{to}/in/{os.path.basename(p)}") for p in paths]
    for k in range(0, len(paths), 40):
        subprocess.run(["soffice", f"-env:UserInstallation=file://{os.path.abspath(out)}/profile", "--headless", "--convert-to", "xlsx:Calc MS Excel 2007 XML", "--outdir", to] + paths[k:k + 40], capture_output=True)


def errors(path):
    wb = openpyxl.load_workbook(path, data_only=True)
    return sum(1 for ws in wb.worksheets for row in ws.iter_rows() for c in row if isinstance(c.value, str) and re.match(r"#(REF|NAME|VALUE|DIV/0|N/A|NUM)", c.value) or isinstance(c.value, str) and c.value.startswith("Err:"))


def saved(path, right):
    """Formulas whose saved result is not what LibreOffice works out, how many have none, and how many there are."""
    f, v, w = (openpyxl.load_workbook(p, data_only=d) for p, d in ((path, False), (path, True), (right, True)))
    off, none, n = [], 0, 0
    for s in f.sheetnames:
        for row in f[s].iter_rows():
            for c in row:
                if c.data_type != "f":
                    continue
                n += 1
                a, b = v[s][c.coordinate].value, w[s][c.coordinate].value
                if a is None:
                    none += b not in (None, "")
                elif isinstance(a, (int, float)) and isinstance(b, (int, float)):
                    if abs(a - b) > 1e-9 * max(1, abs(a), abs(b)):
                        off.append((s, c.coordinate, c.value if isinstance(c.value, str) else "array", a, b))
                elif a != b and not (a in (None, "") and b in (None, "")):
                    off.append((s, c.coordinate, c.value if isinstance(c.value, str) else "array", a, b))
    return off, none, n


bad = {}
tally = collections.Counter()
if "--nocalc" not in sys.argv:
    convert([r[4] for r in made], calc)
    convert(sorted({r[5] for r in made}), calc + "/before")
    for r in made:
        a, b = f"{calc}/{os.path.basename(r[4])}", f"{calc}/before/{os.path.basename(r[5])}"
        if not os.path.exists(a):
            bad[r[4]] = "LibreOffice did not open it"
        elif errors(a) > errors(b):
            bad[r[4]] = f"{errors(a)} errors after, {errors(b)} before"
        else:
            off, none, all_ = saved(r[4], a)
            # a result that was wrong in the book as it came is not looked at
            old = saved(r[5], b)[0]
            tally.update(formulas=all_, without=none)
            if len(off) > len(old):
                bad[r[4]] = f"saved results: {off[:4]}"

count = collections.Counter()
for file, rid, name, why, to, _ in results:
    why = why or bad.get(to)
    kind = "ok" if not why else "refused" if why.startswith("refused") else "wrong"
    count[name, kind] += 1
    count["all", kind] += 1
    if why and verbose:
        print(f"{kind} {rid} [{name}]: {why[:420]}")
for name in dict.fromkeys(k[0] for k in count):
    n = sum(count[name, k] for k in ("ok", "refused", "wrong"))
    print(f"{name:10} {count[name, 'ok']}/{n} right, {count[name, 'refused']} refused, {count[name, 'wrong']} wrong")
if tally:
    print(f"{tally['formulas']} formulas in the copies, {tally['without']} left without a saved result")
