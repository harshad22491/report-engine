"""Lists cut in blocks by a line above each, and columns renamed from one month to the next.

python3 blocks.py <out folder> [number of random books of each kind] [first seed]
"""
import os
import random
import sys

import make
from make import *

make.CASES = CASES = []
case = lambda f: (CASES.append(f), f)[1]
ROUTES = ["Route 7", "Route 12", "Route 3", "Route 21", "Route 9", "Route 15", "Route 4"]
# how the line over a block says its day
DAYS = {
    "night": lambda d: f"NIGHT OF {d:%d/%m/%Y}",
    "dated": lambda d: f"Dated: {d.day}-{d.month}-{d:%y}",
    "date": lambda d: f"DATE : {d:%d.%m.%Y}",
    "weekday": lambda d: f"{d:%A}, {d.day} {d:%B} {d.year}",
    "shift": lambda d: f"Loading sheet for {d:%d-%b-%Y}",
    "real": lambda d: d,
    "beside": lambda d: ["Date:", d],
    "noyear": lambda d: f"DAY {d.day} {d:%b}",
}


def blocks(w, sheets, labels, field, *, repeat=True, total=None, gap=1, style=True, heads=None, make_rows=None, title=None, months=False, sizes=(1, 6), merged=False):
    """`labels[sheet]` is a list of (what is written, value). One block for each."""
    rnd, out = w.rnd, []
    heads = heads or ["VEHICLE", "DRIVER", "TRIPS", "KM"]
    make_rows = make_rows or (lambda k: [f"GJ05{rnd.choice('ABC')}{rnd.randint(1000, 9999)}", rnd.choice(MEN), rnd.randint(1, 9), round(rnd.uniform(20, 400), 1)])
    k = 0
    for name, m in sheets:
        s = w.sheet(name)
        r = 1
        if title:
            s.put(1, 1, title, bold=style)
            r = 3
        if not repeat:
            s.row(r, 1, heads, bold=style, fill="DDDDDD" if style else None)
            r += 1
        for shown, v in labels[name]:
            shown = shown if isinstance(shown, list) else [shown]
            if merged and len(shown) == 1:
                s.merge(r, 1, r, len(heads), shown[0], bold=style)
            else:
                s.row(r, 1, shown, bold=style)
            r += 1
            if repeat:
                s.row(r, 1, heads, bold=style, fill="DDDDDD" if style else None)
                r += 1
            rows = [make_rows(k + i) for i in range(rnd.randint(*sizes))]
            k += len(rows)
            for x in rows:
                s.row(r, 1, x)
                r += 1
            if total:
                a, b = r - len(rows), r - 1
                s.put(r, 1, total, bold=style)
                for j, h in enumerate(heads):
                    if j and all(isinstance(x[j], (int, float)) for x in rows):
                        t = sum(x[j] for x in rows)
                        c = "ABCDEFGHIJ"[j]
                        s.put(r, j + 1, F(f"=SUM({c}{a}:{c}{b})", t), bold=style)
                r += 1
            r += gap
            v = v if isinstance(v, list) else [v]
            out += [x + v + ([D(2026, m, 1)] if months else []) for x in rows]
    field = field if isinstance(field, list) else [field]
    w.want(heads + field + (["Month"] if months else []), out)


def nights(m, n, how, step=1):
    return [(DAYS[how](D(2026, m, 1) + DAY * i * step), D(2026, m, 1) + DAY * i * step) for i in range(n)]


def month_blocks(w, how, n=5, **k):
    names = [(f"{MON[m - 1].upper()} 26", m) for m in (6, 7, 8)]
    blocks(w, names, {a: nights(m, n, how) for a, m in names}, "Date", months=True, **k)


def named(name, f):
    f.__name__ = name
    case(f)


for name, how, k in [
    ("night_of_month_sheets", "night", {}),
    ("night_of_heading_once", "night", dict(repeat=False, gap=0)),
    ("night_of_heading_once_gap_totals", "night", dict(repeat=False, total="TOTAL")),
    ("loading_sheet_for", "shift", dict(total="Total")),
    ("weekday_and_day", "weekday", dict(total="Total")),
    ("date_beside_its_word", "beside", {}),
    ("date_beside_heading_once", "beside", dict(repeat=False, gap=0)),
    ("day_without_year", "noyear", dict(repeat=False, gap=0)),
    ("day_without_year_repeat", "noyear", {}),
    ("real_date_line", "real", dict(merged=True)),
]:
    named(name, lambda w, how=how, k=k: month_blocks(w, how, **k))

for name, k in [("dated_one_sheet", {}), ("dated_no_style", dict(style=False)), ("dated_once_no_style", dict(style=False, repeat=False, gap=0))]:
    named(name, lambda w, k=k: blocks(w, [("Register", 7)], {"Register": nights(7, 8, "dated")}, "Date", **k))


@case
def one_block_on_one_sheet(w):
    names = [("JUN 26", 6), ("JUL 26", 7), ("AUG 26", 8)]
    blocks(w, names, {"JUN 26": nights(6, 4, "night"), "JUL 26": nights(7, 1, "night"), "AUG 26": nights(8, 3, "night")}, "Date", months=True, title="VEHICLE NIGHT REPORT")


ROUTE = [(r, r) for r in ROUTES]
named("routes_repeat", lambda w: blocks(w, [("Collection", 7)], {"Collection": ROUTE}, "Section", total="Total"))
named("routes_heading_once", lambda w: blocks(w, [("Collection", 7)], {"Collection": ROUTE}, "Section", repeat=False, gap=0))
named("routes_two", lambda w: blocks(w, [("Collection", 7)], {"Collection": ROUTE[:2]}, "Section", sizes=(3, 6)))
TWO = [("June 2026", 6), ("July 2026", 7)]
named("routes_on_month_sheets", lambda w: blocks(w, TWO, {"June 2026": ROUTE[:4], "July 2026": ROUTE[:5]}, "Section", months=True, total="Total"))
named("routes_on_month_sheets_heading_once", lambda w: blocks(w, TWO, {"June 2026": ROUTE[:4], "July 2026": ROUTE[:5]}, "Section", months=True, repeat=False, total="Total", gap=0))
named("party_with_its_word", lambda w: blocks(w, [("Ledger", 7)], {"Ledger": [(f"Party : {p}", p) for p in NAMES[:6]]}, "Party", total="Total"))
named("party_beside_its_word", lambda w: blocks(w, [("Ledger", 7)], {"Ledger": [(["Party:", p], p) for p in NAMES[:6]]}, "Party", repeat=False, total="Total"))


@case
def route_and_day_in_one_line(w):
    lab = [(f"{r}   Date: {D(2026, 7, 1 + i // 3):%d/%m/%Y}", [D(2026, 7, 1 + i // 3), r]) for i, r in enumerate(ROUTES[:3] * 2)]
    blocks(w, [("Collection", 7)], {"Collection": lab}, ["Date", "Section"], total="Total")


@case
def own_date_column_and_day_line(w):
    rnd = w.rnd
    rows = lambda k: [f"B{1000 + k}", D(2026, 5, 1) + DAY * rnd.randint(0, 50), rnd.choice(NAMES), rnd.randint(100, 9999)]
    month_blocks(w, "night", heads=["BILL NO", "BILL DATE", "PARTY", "AMOUNT"], make_rows=rows)


# ---------------------------------------------------------------- renamed columns
def renamed(w, change, at, months=(4, 5, 6, 7), when=6, heads=None, rows=None, split=None):
    """Column `at` is called `change` from month `when` on. `split`: the values change too, so it is another column."""
    rnd = w.rnd
    heads = heads or H6
    out = []
    for m in months:
        x = rows(m) if rows else sales(rnd, 14, D(2026, m, 1), m * 100)
        h = list(heads)
        if m >= when:
            h[at] = change
            if split:
                x = [r[:at] + [split(rnd)] + r[at + 1:] for r in x]
        w.sheet(f"{MON[m - 1].upper()} 26").table(1, 1, h, x)
        for r in x:
            if split:
                r = r[:at] + ([None, r[at]] if m >= when else [r[at], None]) + r[at + 1:]
            out.append(r + [D(2026, m, 1)])
    h = list(heads)
    if split:
        h.insert(at + 1, change)
    else:
        h[at] = change
    w.want(h + ["Month"], out)
    if not split:
        w.wants[-1]["also"] = {change: [heads[at]]}


for name, new, at in [("renamed_number", "PIECES", 4), ("renamed_text", "BUYER", 2), ("renamed_code", "DOC REF", 1), ("renamed_first", "ENTERED ON", 0), ("renamed_last", "PRICE", 5)]:
    named(name, lambda w, new=new, at=at: renamed(w, new, at))


@case
def renamed_people(w):
    r = lambda m: [[D(2026, m, 1 + i), w.rnd.choice(MEN) + " " + w.rnd.choice(["Patil", "Shah", "Rao", "Jadhav"]), w.rnd.randint(1, 9), None if i % 3 else "ok"] for i in range(12)]
    renamed(w, "OPERATOR", 1, heads=["DATE", "DRIVER", "TRIPS", "REMARK"], rows=r)


for name, new, at, split in [
    ("other_words_to_number", "WEIGHT", 3, lambda r: round(r.uniform(1, 90), 2)),
    ("other_number_to_words", "GRADE", 5, lambda r: r.choice(["Good", "Fair", "Poor"])),
    ("other_number_to_date", "DUE", 4, lambda r: D(2026, 8, 1) + DAY * r.randint(0, 60)),
    ("other_words_to_code", "VEHICLE", 2, lambda r: f"GJ05A{r.randint(1000, 9999)}"),
]:
    named(name, lambda w, new=new, at=at, split=split: renamed(w, new, at, split=split))


@case
def both_headings_on_one_sheet(w):
    """Both headings stand on the last sheet, so they are two columns."""
    out = []
    for m in (4, 5, 6):
        x = sales(w.rnd, 14, D(2026, m, 1), m * 100)
        h = H6[:4] + [{4: "QTY", 5: "PIECES", 6: "QTY"}[m]] + H6[5:]
        shown = x
        if m == 6:
            h = h[:5] + ["PIECES"] + h[5:]
            shown = [r[:5] + [r[4] * 2] + r[5:] for r in x]
        w.sheet(f"{MON[m - 1].upper()} 26").table(1, 1, h, shown)
        for r in x:
            q = {4: [r[4], None], 5: [None, r[4]], 6: [r[4], r[4] * 2]}[m]
            out.append(r[:4] + q + r[5:] + [D(2026, m, 1)])
    w.want(H6[:4] + ["QTY", "PIECES"] + H6[5:] + ["Month"], out)


@case
def renamed_twice(w):
    out = []
    for m, n in zip((4, 5, 6), ("DRIVER", "OPERATOR", "CREW")):
        x = [[D(2026, m, 1 + i), f"T{m}{i:02}", w.rnd.choice(MEN), w.rnd.randint(1, 9)] for i in range(12)]
        w.sheet(f"{MON[m - 1].upper()} 26").table(1, 1, ["DATE", "TRIP", n, "TONS"], x)
        out += [r + [D(2026, m, 1)] for r in x]
    w.want(["DATE", "TRIP", "CREW", "TONS", "Month"], out)
    w.wants[-1]["also"] = {"CREW": ["DRIVER", "OPERATOR"]}


# ---------------------------------------------------------------- day blocks side by side, a sheet per month
def last(m, y=2026):
    return (D(y + m // 12, m % 12 + 1, 1) - DAY).day


def swapped(d):
    """Typed day first on a machine that reads month first: a date up to the 12th, a text from the 13th."""
    return d.replace(month=d.day, day=d.month) if d.day <= 12 else f"{d:%d/%m/%Y}"


HEADS = {
    "date": lambda d: d,
    "number": lambda d: d.day,
    "text": lambda d: f"{d.day}-{d:%b}",
    "dots": lambda d: f"{d:%d.%m.%y}",
    "slash": lambda d: f"{d.day}/{d.month}",
    "long": lambda d: f"{d:%d/%m/%Y}",
    "swapped": swapped,
    "lastyear": lambda d: d.replace(year=d.year - 1),
    "copied": lambda d: D(d.year, d.month - 1, 1) + DAY * (d.day - 1),
}


def side_by_side(w, styles, *, measures=(("HRS", "TEMP", "LOAD"),), names=None, days=None, merged=True, title=True, typo=None, total=True, weekday=False, entity=("SR", "CODE", "NAME", "ROUTE"), first=4, same_row=False):
    """`styles`: how each month's sheet writes its days. `typo(m, d)`: a heading typed wrong, or None."""
    rnd = w.rnd
    who = [[i + 1, f"{101 + 7 * i:04}", f"{NAMES[i % len(NAMES)]} {chr(65 + i)}", rnd.choice(ROUTES[:3])] for i in range(rnd.randint(6, 12))]
    out = []
    n = len(entity)
    for k, how in enumerate(styles):
        m = first + k
        s = w.sheet(names(m) if names else f"{MON[m - 1]}-26")
        ms = measures[k % len(measures)]
        r = 1
        if title:
            s.put(1, 1, f"DAILY COLLECTION {FULL[m - 1]} 2026", bold=True)
            r = 3
        dates = [D(2026, m, 1) + DAY * i for i in range(days or last(m))]
        s.row(r + 1 + weekday, 1, entity, bold=True, fill="DDDDDD")
        for i, d in enumerate(dates):
            c = n + 1 + i * len(ms)
            shown = (typo(m, d) if typo else None) or HEADS[how](d)
            if merged and len(ms) > 1:
                s.merge(r, c, r, c + len(ms) - 1, shown, bold=True)
            else:
                s.put(r, c, shown, bold=True)
            if weekday:
                s.put(r + 1, c, f"{d:%a}")
            for j, x in enumerate(ms):
                s.put(r + 1 + weekday, c + j, x, bold=True, fill="DDDDDD")
        r += 2 + weekday
        end = n + len(dates) * len(ms)
        if total:
            s.put(r - 1, end + 1, "MONTH TOTAL", bold=True)
        for x in who:
            s.row(r, 1, x[:n])
            amount = 0
            for i, d in enumerate(dates):
                if rnd.random() < 0.08:
                    continue
                v = [round(rnd.uniform(20, 400), 1), round(rnd.uniform(3, 8), 1), round(rnd.uniform(8, 9.5), 1)][: len(ms)]
                for j, y in enumerate(v):
                    s.put(r, n + 1 + i * len(ms) + j, y)
                amount += v[0]
                out.append(x[:n] + [d] + v)
            if total:
                s.put(r, end + 1, round(amount, 1))
            r += 1
    w.want(list(entity) + ["Date"] + list(measures[(len(styles) - 1) % len(measures)]), out)


for a in HEADS:
    if a != "date":
        named(f"days_date_and_{a}", lambda w, a=a: side_by_side(w, ["date", a, "date", a, "date"]))
        named(f"days_plain_{a}", lambda w, a=a: side_by_side(w, ["date", a, "date"], merged=False, title=False, measures=[("QTY", "WT")]))
WORDS = [("Hours", "Temp", "Load"), ("HRS", "TEMP", "LOAD")]
named("days_other_measure_name", lambda w: side_by_side(w, ["date", "number", "date", "number", "date"], measures=WORDS))
named("days_all_numbers", lambda w: side_by_side(w, ["number"] * 4, measures=WORDS, weekday=True))
named("days_no_year_in_names", lambda w: side_by_side(w, ["date", "date", "lastyear", "date"], names=lambda m: FULL[m - 1], title=False))
named("days_no_year_copied", lambda w: side_by_side(w, ["date", "date", "copied", "date"], names=lambda m: MON[m - 1].upper(), title=False))
named("days_copied_31_to_30", lambda w: side_by_side(w, ["date", "date", "copied"], names=lambda m: f"{FULL[m - 1]} 26"))
named("days_one_measure", lambda w: side_by_side(w, ["date", "number", "date"], measures=[("HRS",)]))
WRONG = {
    "month": lambda d: D(2026, d.month + 1, d.day) if d.day == 16 else None,
    "year": lambda d: D(2025, d.month, d.day) if d.day == 9 else None,
    "future": lambda d: D(2036, d.month, d.day) if d.day == 21 else None,
    "last": lambda d: D(2027, d.month, d.day) if d.day == last(d.month) else None,
    "first": lambda d: D(2026, d.month - 1, 1) if d.day == 1 else None,
    "words": lambda d: "1705/2026" if d.day == 17 else None,
    "twice": lambda d: D(2026, d.month, 12) if d.day == 13 else None,
}
for a, f in WRONG.items():
    named(f"day_typed_wrong_{a}", lambda w, f=f: (side_by_side(w, ["date", "date", "date"], typo=lambda m, d: f(d) if m == 5 else None), w.wants[-1].update(notes=1)))


@case
def night_typed_wrong(w):
    lab = nights(6, 8, "night")
    lab[4] = ("NIGHT OF 05/07/2026", lab[4][1])
    blocks(w, [("JUN 26", 6)], {"JUN 26": lab}, "Date", months=True)
    w.wants[-1]["notes"] = 1


def tens(m):
    """Three bills a month: from the 1st to the 10th, and so on."""
    a = D(2026, m, 1)
    for i, n in ((0, 9), (10, 19), (20, last(m) - 1)):
        yield a + DAY * i, a + DAY * n


@case
def ten_day_bills(w):
    names = [(FULL[m - 1], m) for m in (4, 5, 6)]
    lab = {a: [(f"BILL OF COLLECTION  {x:%d/%m/%Y} TO {y:%d/%m/%Y}", [x, y]) for x, y in tens(m)] for a, m in names}
    blocks(w, names, lab, ["From", "To"], months=True, total="Total", gap=3, sizes=(4, 8))


@case
def ten_day_bills_one_sheet(w):
    lab = [(f"From {x:%d-%b-%Y} to {y:%d-%b-%Y}", [x, y]) for m in (4, 5) for x, y in tens(m)]
    blocks(w, [("Bills", 4)], {"Bills": lab}, ["From", "To"], repeat=False, gap=0)


@case
def group_row_between_line_and_headings(w):
    """The line with the days, then a plain row of group names, then the coloured headings."""
    rnd, out = w.rnd, []
    for m in (5, 6):
        s = w.sheet(FULL[m - 1])
        r = 1
        for x, y in tens(m):
            s.put(r, 1, f"HIRE BILL  {x:%d/%m/%Y} TILL {y:%d/%m/%Y}", bold=True)
            s.merge(r + 1, 3, r + 1, 4, "HOURS")
            s.merge(r + 1, 5, r + 1, 6, "CUTS")
            rows = [[i + 1, rnd.choice(NAMES), rnd.randint(10, 900), rnd.randint(10, 900), rnd.randint(0, 90), rnd.randint(0, 90)] for i in range(rnd.randint(4, 8))]
            s.row(r + 2, 1, ["SR", "PARTY", "DAY", "NIGHT", "ADVANCE", "FUEL"], bold=True, fill="CCCCCC")
            for i, v in enumerate(rows):
                s.row(r + 3 + i, 1, v)
            e = r + 3 + len(rows)
            s.row(e, 1, [None, "GESAMT"] + [F(f"=SUM({c}{r + 3}:{c}{e - 1})", sum(v[j] for v in rows)) for j, c in ((2, "C"), (3, "D"), (4, "E"), (5, "F"))], bold=True)
            out += [v + [x, y, D(2026, m, 1)] for v in rows]
            r = e + 4
    w.want(["SR", "PARTY", "DAY", "NIGHT", "ADVANCE", "FUEL", "From", "To", "Month"], out)


@case
def sub_totals_inside_month_sheets(w):
    """A long list with a sub total after each ten days, and nothing that names the parts."""
    out = []
    for m in (5, 6, 7):
        s = w.sheet(f"{FULL[m - 1][:3]} 2026")
        s.row(1, 1, H6, bold=True)
        r = 2
        rows = sales(w.rnd, 30, D(2026, m, 1), m * 100)
        for k in range(0, 30, 10):
            for x in rows[k : k + 10]:
                s.row(r, 1, x)
                r += 1
            s.row(r, 1, [None, None, "Sub total", None, F(f"=SUM(E{r - 10}:E{r - 1})", sum(x[4] for x in rows[k : k + 10]))], bold=True)
            r += 1
        out += [x + [D(2026, m, 1)] for x in rows]
    w.want(H6 + ["Month"], out)


@case
def months_below_one_another(w):
    lab = [(f"{FULL[m - 1]} 2026", D(2026, m, 1)) for m in (4, 5, 6, 7)]
    blocks(w, [("Register", 7)], {"Register": lab}, "Month", sizes=(3, 6))


@case
def two_lists_same_headings(w):
    """Not blocks: two lists with a title each stay two lists."""
    s, rnd = w.sheet("Register"), w.rnd
    r = 1
    for t in ("Purchases", "Sales returns"):
        s.put(r, 1, t, bold=True)
        rows = sales(rnd, 9, D(2026, 7, 1), rnd.randint(1, 900))
        r = s.table(r + 1, 1, H6, rows) + 2
        w.want(H6, rows)


# ---------------------------------------------------------------- random ones
def block_mix(seed):
    def f(w):
        rnd = w.rnd
        k = dict(repeat=rnd.random() < 0.6, style=rnd.random() < 0.75, gap=rnd.choice([0, 1, 1, 2]), total=rnd.choice([None, "Total", "TOTAL", "Sub total"]), title=rnd.choice([None, "DAILY REGISTER", "Collection of all routes"]), merged=rnd.random() < 0.3)
        if k["repeat"] and not k["style"]:
            k["gap"] = max(k["gap"], 1)
        k["sizes"] = rnd.choice([(1, 5), (2, 6), (3, 12)])
        months = rnd.random() < 0.6
        ms = [6, 7, 8][:rnd.randint(2, 3)] if months else [7]
        names = [(f"{MON[m - 1].upper()} 26", m) if months else ("Register", m) for m in ms]
        kind = rnd.choice(["day", "day", "route", "word"])
        n = rnd.randint(3, 7)
        if kind == "day":
            how = rnd.choice([h for h in DAYS if h != "noyear" or months])
            blocks(w, names, {a: nights(m, n, how, rnd.choice([1, 1, 2])) for a, m in names}, "Date", months=months, **k)
        elif kind == "route":
            blocks(w, names, {a: [(r, r) for r in rnd.sample(ROUTES, n)] for a, m in names}, "Section", months=months, **k)
        else:
            word = rnd.choice(["Party", "Salesman", "Line"])
            two = rnd.random() < 0.4
            blocks(w, names, {a: [([f"{word}:", p] if two else f"{word}: {p}", p) for p in rnd.sample(NAMES, n)] for a, m in names}, word, months=months, **k)

    f.__name__ = f"blocks{seed}"
    return f


def rename_mix(seed):
    def f(w):
        rnd = w.rnd
        at = rnd.randint(0, 5)
        new = [["ENTERED ON", "BOOKED"], ["DOC REF", "SLIP"], ["BUYER", "CUSTOMER"], ["PRODUCT", "MATERIAL"], ["PIECES", "NOS"], ["PRICE", "CHARGE"]][at]
        other = {
            "num": lambda r: r.randint(1, 500),
            "words": lambda r: r.choice(["Good", "Fair", "Poor", "Rework"]),
            "date": lambda r: D(2026, 8, 1) + DAY * r.randint(0, 60),
        }
        own = ["date", "code", "words", "words", "num", "num"][at]
        split = None
        if rnd.random() < 0.4:
            split = other[rnd.choice([k for k in other if k != own])]
        months = rnd.choice([(4, 5, 6), (6, 7, 8, 9), (11, 12)])
        renamed(w, rnd.choice(new), at, months=months, when=months[rnd.randint(1, len(months) - 1)], split=split)

    f.__name__ = f"renamed{seed}"
    return f


def day_mix(seed):
    def f(w):
        rnd = w.rnd
        k = rnd.randint(2, 5)
        styles = [rnd.choice(list(HEADS)) for _ in range(k)]
        if rnd.random() < 0.7:
            styles[0] = "date"
        measures = rnd.choice([[("HRS", "TEMP", "LOAD")], WORDS, [("QTY", "WT")], [("HRS",)]])
        names = rnd.choice([None, lambda m: f"{FULL[m - 1]} 2026", lambda m: f"{MON[m - 1].upper()} 26"])
        wrong = rnd.choice([None, None] + list(WRONG.values()))
        bad = 4 + rnd.randrange(k)
        ok = styles[bad - 4] in ("date", "long", "dots")
        side_by_side(w, styles, measures=measures, names=names, merged=rnd.random() < 0.6, title=rnd.random() < 0.6, total=rnd.random() < 0.5, weekday=rnd.random() < 0.3, typo=(lambda m, d: wrong(d) if m == bad else None) if wrong and ok else None)
        if wrong and ok:
            w.wants[-1]["notes"] = 1

    f.__name__ = f"days{seed}"
    return f


if __name__ == "__main__":
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    first = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    CASES += [m(s) for s in range(first, first + n) for m in (block_mix, rename_mix, day_mix)]
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    for i, f in enumerate(CASES):
        w = W(f.__name__, random.Random(9000 + i))
        f(w)
        w.save(out)
    print(len(CASES), "cases")
