"""Books that go on: `chain.py folder programs [cases] [seed] [-v]`.

Lists with a total after each month, week, fortnight, ten days or day inside one sheet, and month sheets with hidden, nearly
empty columns. Every book is made with a few periods; then the records of the next ones are written by the engine, one
period after the other, each into the file the write before gave. After every write the file is read back with the
engine's own reader, and cell by cell it has to be the book the generator makes with that many periods."""
import calendar, datetime as dt, json, os, random, re, subprocess, sys, zipfile
import openpyxl
from openpyxl.styles import Font, PatternFill
from openpyxl.utils import get_column_letter as L
from openpyxl.utils.cell import coordinate_to_tuple

DAY = dt.timedelta(days=1)
MONTHS = [calendar.month_name[i] for i in range(13)]
PARTIES = ["Asha Textiles", "Blue Star", "Chirag & Sons", "Delta Agro", "Eastern Mills", "Farida"]
ITEMS = ["Clamp", "Nut 6mm", "Bracket", "Hinge", "Screw 1in"]


def starts(span, first, n):
    """First days of n periods."""
    out, d = [], first
    while len(out) < n:
        out.append(d)
        if span == "month":
            d = (d.replace(day=1) + 31 * DAY).replace(day=1)
        elif span == "week":
            d = d + 7 * DAY
        elif span == "day":
            d = d + DAY
        else:
            cut = [16] if span == "half" else [11, 21]
            later = [c for c in cut if c > d.day]
            d = d.replace(day=later[0]) if later else (d.replace(day=1) + 31 * DAY).replace(day=1)
    return out


def last_day(span, d):
    return starts(span, d, 2)[1] - DAY


def draw(seed):
    r = random.Random(f"chain{seed}")
    o = {
        "span": r.choice(["month", "month", "month", "week", "half", "ten", "day"]),
        "sheets": r.random() < 0.35,
        "gap": r.choice([0, 1, 1, 2]),
        "lead": r.choice([0, 0, 0, 1]),
        "text": r.choice(["TOTAL", "name", "name", "Month total", "none", "count"]),
        "at": r.choice([0, 2, 3]),
        "merged": r.random() < 0.2,
        "sum": r.choice(["SUM", "SUM", "SUBTOTAL", "typed"]),
        "second": r.choice([None, None, "average", "to date"]),
        "grand": r.choice([None, None, None, "half", "plus", "sum"]),
        "balance": r.random() < 0.3,
        "dates": r.choice(["real", "real", "text", "once"]),
        "serial": r.choice([None, "again", "on"]),
        "sparse": r.random() < 0.4,
        "groups": r.random() < 0.3,
        "open": r.random() < 0.25,
        "bold": r.random() < 0.7,
        "seed": seed,
    }
    return fix(o)


def fix(o):
    if o["span"] == "month":
        o["sheets"] = False
    if o["sheets"] and o["span"] == "day":
        o["span"] = "week"
    if o["text"] == "Month total" and o["span"] != "month":
        o["text"] = "name"
    if o["sum"] != "SUM":
        o["balance"] = False
    if o["sum"] == "typed":
        o["second"] = None
    if o["grand"] and (o["open"] or o["sheets"] or o["sum"] != "SUM"):
        o["grand"] = None
    if o["second"] or o["lead"]:
        o["grand"] = None
    # a line without a word and with formulas is a total only when it adds up
    if o["span"] == "day" and o["dates"] == "once":
        o["dates"] = "real"
    if o["at"] == 0 and o["serial"]:
        o["at"] = 2
    if o["open"]:
        o["grand"] = None
    if o["sum"] == "typed":
        # typed figures under one record, without a word: nobody can tell that they are a total
        o["text"] = "TOTAL" if o["text"] == "none" else o["text"]
        o["at"] = 2 if o["at"] == 3 and not o["sparse"] else o["at"]
    return o


BASE = dict(span="month", sheets=False, gap=1, lead=0, text="name", at=0, merged=False, sum="SUM", second=None, grand=None,
            balance=False, dates="real", serial=None, sparse=False, groups=False, open=False, bold=True, seed=0)
NAMED = {
    "a_total_after_each_month": {},
    "a_month_total_without_the_month": dict(text="Month total", at=2, dates="text", serial="on"),
    "no_free_row_behind_the_total": dict(gap=0),
    "a_free_row_before_the_total": dict(lead=1),
    "weeks_by_number": dict(span="week", text="count"),
    "fortnights": dict(span="half"),
    "ten_days": dict(span="ten"),
    "days": dict(span="day", text="TOTAL"),
    "the_last_month_has_no_total_yet": dict(open=True),
    "a_total_to_date": dict(second="to date"),
    "a_balance_brought_forward": dict(balance=True),
    "one_grand_total_naming_the_months": dict(grand="plus"),
    "one_grand_total_as_a_sum": dict(grand="sum"),
    "half_of_everything": dict(grand="half"),
    "typed_totals": dict(sum="typed"),
    "a_hidden_column_nearly_empty": dict(sparse=True, groups=True),
    "month_sheets_with_weeks": dict(span="week", sheets=True, text="count"),
    "month_sheets_with_fortnights": dict(span="half", sheets=True),
    "month_sheets_with_a_hidden_column": dict(span=None, sheets=True, sparse=True, groups=True, serial="again", dates="text"),
    "month_sheets_with_a_hidden_column_and_no_groups": dict(span=None, sheets=True, sparse=True),
}


def records(o, k, start, end, n):
    r = random.Random(f"{o['seed']}/{k}")
    days = (end - start).days + 1
    on = sorted(r.randrange(days) for _ in range(n)) if days > 1 else [0] * n
    if o["dates"] == "once":
        # two or three records a day
        on = [on[i // 3 * 3] for i in range(n)]
    out = []
    for i, d in enumerate(on):
        out.append({"DATE": start + d * DAY, "PARTY": r.choice(PARTIES), "ITEM": r.choice(ITEMS), "CODE": f"Z{r.randrange(100, 999)}A" if r.random() < 0.06 and k < 2 else None,
                    "QTY": r.randrange(2, 90), "RATE": r.randrange(3, 40), "PAID": r.choice([0, 0, 50, 120, 300])})
    return out


def heads(o):
    h = (["SR"] if o["serial"] else []) + ["DATE", "PARTY", "ITEM"] + (["CODE"] if o["sparse"] else [])
    return h + ["QTY", "RATE", "AMOUNT", "PAID"] + (["BALANCE"] if o["balance"] else [])


def label(o, start, k, nth):
    end = last_day(o["span"] or "month", start)
    if o["text"] == "name":
        if o["span"] == "month":
            return f"{MONTHS[start.month]} total"
        if o["span"] == "day":
            return f"Total {start:%d/%m/%Y}"
        if o["span"] == "week":
            return f"Week {nth} total"
        return f"Total {start.day}-{end.day} {MONTHS[start.month][:3]}"
    if o["text"] == "count":
        return f"Total {nth}" if o["span"] == "week" else "TOTAL"
    return {"none": None}.get(o["text"], o["text"])


def make(o, plan):
    """The book with the periods of `plan`: (start, end, records, closed)."""
    wb = openpyxl.Workbook()
    wb.remove(wb.active)
    h = heads(o)
    col = {x: i + 1 for i, x in enumerate(h)}
    sheets, values = {}, {}
    count = 0
    for k, (start, end, recs, closed) in enumerate(plan):
        name = f"{MONTHS[start.month][:3]} {start.year}" if o["sheets"] else "REGISTER"
        if name not in sheets:
            ws = wb.create_sheet(name)
            ws.cell(1, 1, f"Register for {MONTHS[start.month]} {start.year}" if o["sheets"] else "Register").font = Font(bold=True)
            r = 3
            if o["groups"]:
                a = col["QTY"]
                ws.cell(r, a, "GOODS").font = Font(bold=True)
                ws.merge_cells(start_row=r, start_column=a, end_row=r, end_column=len(h))
                r += 1
            for x, c in col.items():
                y = ws.cell(r, c, x)
                if o["bold"]:
                    y.font = Font(bold=True)
                    y.fill = PatternFill("solid", fgColor="DDEBF7")
                ws.column_dimensions[L(c)].width = 14
            if o["sparse"]:
                ws.column_dimensions[L(col["CODE"])].hidden = True
            sheets[name] = {"ws": ws, "r": r + 1, "first": r + 1, "tot": [], "prev": None, "n": 0, "bal": 0, "date": None}
        s = sheets[name]
        ws = s["ws"]
        s["n"] += 1

        def put(r, c, v, value=None):
            x = ws.cell(r, c, v)
            values[name, r, c] = v if value is None else value
            if isinstance(v, dt.date):
                x.number_format = "dd/mm/yyyy"
            return x

        if s["n"] > 1:
            s["r"] += o["gap"]
        a = r = s["r"]
        before = None
        for i, q in enumerate(recs):
            if o["serial"]:
                count = i + 1 if o["serial"] == "again" else count + 1
                put(r, 1, count)
            day = q["DATE"]
            if o["dates"] == "text":
                put(r, col["DATE"], f"{day:%d-%m-%Y}")
            elif o["dates"] != "once" or day != before:
                put(r, col["DATE"], day)
            before = day
            for x in ("PARTY", "ITEM", "CODE", "QTY", "RATE", "PAID"):
                if x in col and q[x] is not None:
                    put(r, col[x], q[x])
            z = {x: f"{L(c)}{r}" for x, c in col.items()}
            put(r, col["AMOUNT"], f"={z['QTY']}*{z['RATE']}", q["QTY"] * q["RATE"])
            if o["balance"]:
                b = L(col["BALANCE"])
                s["bal"] += q["QTY"] * q["RATE"] - q["PAID"]
                up = f"{b}{r-1}" if i else (f"{b}{s['prev'][1]}" if s["prev"] else None)
                put(r, col["BALANCE"], f"={up}+{z['AMOUNT']}-{z['PAID']}" if up else f"={z['AMOUNT']}-{z['PAID']}", s["bal"])
            r += 1
        z = r - 1
        if closed and o["span"]:
            r += o["lead"]
            t = label(o, start, k, s["n"])
            if t:
                y = put(r, o["at"] + 1, t)
                if o["merged"] and not (o["at"] == 2 and "CODE" in col and o["sparse"]):
                    ws.merge_cells(start_row=r, start_column=o["at"] + 1, end_row=r, end_column=o["at"] + 2) if o["at"] + 2 < col["QTY"] else None
                y.font = Font(bold=True)
            for x in ("QTY", "AMOUNT", "PAID"):
                c = col[x]
                v = sum(q["QTY"] * q["RATE"] if x == "AMOUNT" else q[x] for q in recs)
                f = {"SUM": f"=SUM({L(c)}{a}:{L(c)}{z})", "SUBTOTAL": f"=SUBTOTAL(9,{L(c)}{a}:{L(c)}{z})", "typed": v}[o["sum"]]
                put(r, c, f, v).font = Font(bold=True)
            s["tot"].append(r)
            s["prev"] = (a, z, r)
            if o["second"]:
                r += 1
                put(r, o["at"] + 1, "Average" if o["second"] == "average" else "Total to date")
                c = col["QTY"]
                v = [sum(q["QTY"] for q in recs) / len(recs), sum(q["QTY"] for p in plan if (MONTHS[p[0].month][:3] in name or not o["sheets"]) and p[0] <= start for q in p[2])]
                if o["second"] == "average":
                    put(r, c, f"=AVERAGE({L(c)}{a}:{L(c)}{z})", v[0])
                else:
                    was = f"{L(c)}{s['date']}+" if s["date"] else ""
                    put(r, c, f"={was}{L(c)}{r-1}", v[1])
                    s["date"] = r
            r += 1
        elif not o["span"]:
            r += 1
            for x in ("QTY", "AMOUNT", "PAID"):
                c = col[x]
                v = sum(q["QTY"] * q["RATE"] if x == "AMOUNT" else q[x] for q in recs)
                put(r, c, f"=SUM({L(c)}{a}:{L(c)}{z})", v)
            r += 1
        else:
            s["prev"] = (a, z, None)
        s["r"] = r
    if o["grand"]:
        s = sheets["REGISTER"]
        r = s["r"] + 1
        s["ws"].cell(r, o["at"] + 1, "GRAND TOTAL").font = Font(bold=True)
        values["REGISTER", r, o["at"] + 1] = "GRAND TOTAL"
        for x in ("QTY", "AMOUNT", "PAID"):
            c = L(col[x])
            f = {"half": f"=SUM({c}{s['first']}:{c}{s['tot'][-1]})/2", "plus": "=" + "+".join(f"{c}{t}" for t in s["tot"]),
                 "sum": "=SUM(" + ",".join(f"{c}{t}" for t in s["tot"]) + ")"}[o["grand"]]
            s["ws"].cell(r, col[x], f)
            values["REGISTER", r, col[x]] = sum(q["QTY"] * q["RATE"] if x == "AMOUNT" else q[x] for p in plan for q in p[2])
    return wb, values


def plan(o):
    """The periods the book is made with, and the steps after it: each a list of periods."""
    r = random.Random(f"plan{o['seed']}")
    span = o["span"] or "month"
    first = dt.date(2026, r.randrange(2 if o["sheets"] else 1, 8), 1)
    if span == "week":
        first -= first.weekday() * DAY
    if span == "day":
        first += r.randrange(20) * DAY
    many = {"month": 3, "week": 5, "half": 4, "ten": 5, "day": 6}[span]
    all_ = starts(span, first, 40)
    parts = []
    for s in all_:
        e = last_day(span, s)
        if o["sheets"] and s.month != e.month:
            # a week over the end of the month stands on both sheets
            cut = e.replace(day=1)
            parts += [(s, cut - DAY), (cut, e)]
        else:
            parts.append((s, e))
    if o["sheets"] and span == "week":
        while parts[0][0].day != 1:
            parts.pop(0)
    if o["sheets"] and o["span"]:
        # at least a whole month before the last one
        month = [i for i, p in enumerate(parts) if p[0].day == 1]
        many = month[1] + r.randrange(1, 4)
    per = [r.randrange(3, 9) for _ in parts]
    recs = [(s, e, records(o, k, s, e, n)) for k, ((s, e), n) in enumerate(zip(parts, per))]
    s, e, last = recs[many - 1]
    keep = max(1, len(last) - 2)
    base = [(*p, True) for p in recs[:many - 1]] + [(s, e, last[:keep], not o["open"])]
    steps = [[(*p, True) for p in recs[:many - 1]] + [(s, e, last, not o["open"])]]
    more = 3 if not (o["sheets"] and o["span"]) else 7
    for k in range(more):
        steps.append([(*p, True) for p in recs[:many + 1 + k]])
    return base, steps


def value(v, x, o):
    if v is None:
        return "Null"
    if isinstance(v, dt.date):
        return {"Date": v.isoformat()}
    return {"Text": v} if isinstance(v, str) else {"Int": v}


def plain(v):
    if isinstance(v, dt.datetime):
        v = v.date()
    if isinstance(v, str):
        return v.replace(" ", "").upper() if v.startswith("=") else v.strip()
    return v


def same(a, b):
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(a - b) < 0.006
    return a == b


def save(wb, values, to):
    """With the results of the formulas, as Excel stores them."""
    wb.save(to + ".tmp")
    a, b = zipfile.ZipFile(to + ".tmp"), zipfile.ZipFile(to, "w", zipfile.ZIP_DEFLATED)
    of = {f"xl/worksheets/sheet{i}.xml": n for i, n in enumerate(wb.sheetnames, 1)}
    for n in a.namelist():
        x = a.read(n)
        if n in of:
            def put(m):
                r, c = coordinate_to_tuple(m[2])
                return f'{m[1]}{m[3]}<v>{values[of[n], r, c]}</v></c>'
            x = re.sub(r'(<c r="([A-Z]+\d+)"[^>]*>)(<f>[^<]*</f>)<v\s*/?>(?:</v>)?</c>', put, x.decode()).encode()
        b.writestr(n, x)
    b.close()
    os.remove(to + ".tmp")


def run(name, o, folder, programs, verbose):
    where = f"{folder}/{name}"
    os.makedirs(where, exist_ok=True)
    base, steps = plan(o)
    save(*make(o, base), f"{where}/0.xlsx")
    at, had = f"{where}/0.xlsx", base
    regions = lambda p: json.loads(subprocess.run([f"{programs}/regions", "--json", p], capture_output=True, text=True).stdout)
    before = regions(at)
    for n, want in enumerate(steps, 1):
        if len(before) != 1:
            return f"step {n}: {len(before)} lists read, not one: {[(r['id'], len(r['rows'])) for r in before]}"
        region = before[0]
        k = len(had) - 1
        old = {len(had) - 1: len(had[-1][2])}
        fresh = [(p[0], q) for i, p in enumerate(want) for j, q in enumerate(p[2]) if i > k or i == k and j >= old[k]]
        rows = []
        for start, q in fresh:
            cells = []
            for f in region["fields"]:
                x = f["heading"].split(" / ")[-1]
                v = q.get(x)
                if f["derived"]:
                    v = q["DATE"].replace(day=1) if x == "Month" else q["DATE"]
                cells.append({"value": value(v, x, o), "at": "", "formula": False})
            rows.append({"cells": cells})
        to = f"{where}/{n}.xlsx"
        json.dump(dict(region, rows=rows), open(f"{where}/{n}.json", "w"))
        r = subprocess.run([f"{programs}/fill", at, f"{where}/{n}.json", to], capture_output=True, text=True)
        if r.returncode:
            return f"step {n}: refused: {(r.stdout + r.stderr).strip()[-200:]}"
        if r.stdout.strip():
            return f"step {n}: said {r.stdout.strip()[:200]!r}"
        true, values = make(o, want)
        got, had_ = openpyxl.load_workbook(to), openpyxl.load_workbook(to, data_only=True)
        if got.sheetnames != true.sheetnames:
            return f"step {n}: sheets {got.sheetnames}, meant {true.sheetnames}"
        bad = []
        for ws in true:
            g, d = got[ws.title], had_[ws.title]
            for r in range(1, max(ws.max_row, g.max_row) + 1):
                for c in range(1, max(ws.max_column, g.max_column) + 1):
                    a, b = plain(ws.cell(r, c).value), plain(g.cell(r, c).value)
                    if o["sum"] == "typed" and isinstance(b, str) and b.startswith("=SUM(") and same(a, d.cell(r, c).value):
                        continue
                    if not same(a, b):
                        bad.append(f"{ws.title}!{L(c)}{r} is {b!r}, meant {a!r}")
                    elif isinstance(a, str) and a.startswith("=") and not same(values.get((ws.title, r, c)), d.cell(r, c).value):
                        bad.append(f"{ws.title}!{L(c)}{r} shows {d.cell(r, c).value!r}, meant {values.get((ws.title, r, c))!r}")
            if [k for k, x in g.column_dimensions.items() if x.hidden] != [k for k, x in ws.column_dimensions.items() if x.hidden]:
                bad.append(f"{ws.title}: other hidden columns")
        if bad:
            return f"step {n}: {len(bad)} cells: {bad[:4]}"
        after = regions(to)
        if [r["id"].split(" / ")[1:] for r in after] != [r["id"].split(" / ")[1:] for r in before]:
            return f"step {n}: lists {[r['id'] for r in after]}, were {[r['id'] for r in before]}"
        a, b = after[0], before[0]
        if [f["heading"] for f in a["fields"]] != [f["heading"] for f in b["fields"]]:
            return f"step {n}: headings {[f['heading'] for f in a['fields']]}"
        records_ = sum(len(p[2]) for p in want)
        if len(a["rows"]) != records_:
            return f"step {n}: {len(a['rows'])} records, meant {records_}"
        i = {f["heading"].split(" / ")[-1]: k for k, f in enumerate(a["fields"])}
        for r, q in zip(a["rows"], (q for p in want for q in p[2])):
            for x in ("DATE", "PARTY", "CODE", "QTY"):
                v = r["cells"][i[x]]["value"] if x in i else value(q[x], x, o)
                if v != value(q[x], x, o):
                    return f"step {n}: {x} read as {v}, meant {q[x]}"
        at, before, had = to, after, want
    return None


def no_column(folder, programs):
    """A value for which the sheet has no column is not dropped in silence."""
    o = fix(dict(BASE))
    base, _ = plan(o)
    at = f"{folder}/no_column.xlsx"
    save(*make(o, base), at)
    region = json.loads(subprocess.run([f"{programs}/regions", "--json", at], capture_output=True, text=True).stdout)[0]
    region["fields"].append(dict(region["fields"][1], heading="REMARKS"))
    row = {"cells": region["rows"][-1]["cells"] + [{"value": {"Text": "later"}, "at": "", "formula": False}]}
    json.dump(dict(region, rows=[row]), open(f"{folder}/no_column.json", "w"))
    r = subprocess.run([f"{programs}/fill", at, f"{folder}/no_column.json", f"{folder}/no_column_1.xlsx"], capture_output=True, text=True)
    return None if r.returncode or "REMARKS" in r.stdout else "nothing said about a value without a column"


if __name__ == "__main__":
    args = [a for a in sys.argv[1:] if a != "-v"]
    folder, programs = args[:2]
    os.makedirs(folder, exist_ok=True)
    cases = {k: fix(dict(BASE, **v)) for k, v in NAMED.items()}
    seed = int(args[3]) if len(args) > 3 else 1
    for k in range(int(args[2]) if len(args) > 2 else 20):
        cases[f"chain{seed + k}"] = draw(seed + k)
    from concurrent.futures import ThreadPoolExecutor
    with ThreadPoolExecutor(3) as pool:
        said = list(pool.map(lambda c: (c[0], run(*c, folder, programs, True)), cases.items()))
    said.append(("no_column", no_column(folder, programs)))
    bad = [s for s in said if s[1]]
    for name, why in bad:
        print(f"{name}\n    {why}")
    print(f"chains {len(said) - len(bad)}/{len(said)} right")
    sys.exit(bool(bad))
