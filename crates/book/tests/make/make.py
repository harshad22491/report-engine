"""Builds workbooks with nasty layouts and a known right answer: python3 make.py <out folder>.

Each case is a function decorated with @case. It fills a `W` and says what the reader must find with `want`.
Out: <case>.xlsx (or several files) and <case>.json: [{"fields": [...], "rows": [[...]]}], in any order.
"""
import datetime as dt
import json
import os
import random
import re
import sys
import zipfile

import openpyxl
from openpyxl.styles import Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter as L
from openpyxl.worksheet.formula import ArrayFormula
from openpyxl.worksheet.table import Table

D, DAY = dt.date, dt.timedelta(days=1)
CASES = []
MON = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split()
FULL = "January February March April May June July August September October November December".split()


class F:
    """A formula and the value Excel saved for it."""

    def __init__(self, f, v):
        self.f, self.v = f, v


def js(v):
    if isinstance(v, F):
        v = v.v
    if isinstance(v, dt.datetime):
        return v.strftime("%Y-%m-%dT%H:%M:%S")
    if isinstance(v, dt.date):
        return v.isoformat()
    if isinstance(v, float) and v == int(v):
        return int(v)
    return v


class W:
    def __init__(self, name, rnd):
        self.name, self.rnd, self.books, self.wants = name, rnd, [], []
        self.new(name + ".xlsx")

    def new(self, file):
        self.wb = openpyxl.Workbook()
        self.wb.remove(self.wb.active)
        self.cache = {}
        self.books.append((file, self.wb, self.cache))
        return self

    def sheet(self, title):
        return S(self, self.wb.create_sheet(title))

    def want(self, fields, rows):
        self.wants.append({"fields": list(fields), "rows": [[js(v) for v in r] for r in rows]})

    def save(self, out):
        for file, wb, cache in self.books:
            p = os.path.join(out, file)
            wb.save(p)
            if cache:
                patch(p, {ws.title: f"xl/worksheets/sheet{i}.xml" for i, ws in enumerate(wb.worksheets, 1)}, cache)
        json.dump({"files": [b[0] for b in self.books], "want": self.wants}, open(os.path.join(out, self.name + ".json"), "w"))


def patch(path, parts, cache):
    """openpyxl cannot save the results of formulas; put them in."""
    z = zipfile.ZipFile(path)
    data = {i: z.read(i) for i in z.namelist()}
    z.close()
    for title, part in parts.items():
        x = data[part].decode()

        def sub(m):
            v = cache.get((title, m[2]))
            attrs = re.sub(r' t="\w+"', "", m[3])
            if v is None:
                return m[0]
            if isinstance(v, str):
                attrs += ' t="str"'
                v = v.replace("&", "&amp;").replace("<", "&lt;")
            elif isinstance(v, dt.date):
                v = (dt.datetime(v.year, v.month, v.day) - dt.datetime(1899, 12, 30)).days
            return f'<c r="{m[2]}"{attrs}>{m[4]}<v>{v}</v></c>'

        x = re.sub(r'(<c r="([A-Z]+\d+)"([^>]*)>)(<f.*?</f>|<f[^>]*/>)<v\s*(?:/>|></v>)</c>', sub, x)
        data[part] = x.encode()
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as o:
        for k, v in data.items():
            o.writestr(k, v)


THIN = Border(*[Side(style="thin")] * 4)


class S:
    def __init__(self, w, ws):
        self.w, self.ws = w, ws

    def put(self, r, c, v, bold=False, fill=None, fmt=None, border=False):
        if v is None:
            return
        cell = self.ws.cell(r, c)
        if isinstance(v, F):
            cell.value = v.f
            self.w.cache[(self.ws.title, cell.coordinate)] = v.v
        else:
            cell.value = v
        if fmt:
            cell.number_format = fmt
        elif isinstance(v, dt.datetime):
            cell.number_format = "dd/mm/yyyy hh:mm"
        elif isinstance(v, dt.date) or isinstance(v, F) and isinstance(v.v, dt.date):
            cell.number_format = "dd/mm/yyyy"
        if bold:
            cell.font = Font(bold=True)
        if fill:
            cell.fill = PatternFill("solid", fgColor=fill)
        if border:
            cell.border = THIN

    def row(self, r, c, vs, **k):
        for i, v in enumerate(vs):
            self.put(r, c + i, v, **k)

    def merge(self, r1, c1, r2, c2, v=None, **k):
        self.put(r1, c1, v, **k)
        self.ws.merge_cells(start_row=r1, start_column=c1, end_row=r2, end_column=c2)

    def table(self, r, c, heads, rows, bold=True, fill="DDDDDD", fmts=None):
        self.row(r, c, heads, bold=bold, fill=fill)
        for i, x in enumerate(rows, 1):
            for j, v in enumerate(x):
                self.put(r + i, c + j, v, fmt=(fmts or {}).get(j))
        return r + len(rows) + 1


def case(f):
    CASES.append(f)
    return f


# ---------------------------------------------------------------- data
NAMES = "Asha Textiles,Bharat Stores,Chirag & Sons,Deepak Trading,Eastern Mills,Fine Arts,Gopal Bros,Hind Metals,Indus Paper,Jaya Foods".split(",")
MEN = "Ramesh,Suresh,Mahesh,Dinesh,Ganesh,Naresh,Hitesh,Jignesh,Kamlesh,Lokesh,Mukesh,Nilesh".split(",")
ITEMS = "Bolt 6mm,Nut 6mm,Washer,Screw 1in,Rivet,Hinge,Clamp,Bracket".split(",")
H6 = ["DATE", "CHALLAN NO", "PARTY", "ITEM", "QTY", "RATE"]


def sales(rnd, n, start=D(2026, 7, 1), no=100, per=3):
    return [[start + DAY * (i // per), f"CH-{no + i}", rnd.choice(NAMES), rnd.choice(ITEMS), rnd.randint(1, 500), round(rnd.uniform(5, 90), 2)] for i in range(n)]


def month_days(y, m):
    a = D(y, m, 1)
    while a.month == m:
        yield a
        a += DAY


# ---------------------------------------------------------------- lists
@case
def plain(w):
    rows = sales(w.rnd, 25)
    w.sheet("Sheet1").table(1, 1, H6, rows)
    w.want(H6, rows)


@case
def plain_no_style(w):
    rows = sales(w.rnd, 12)
    w.sheet("Sheet1").table(1, 1, H6, rows, bold=False, fill=None)
    w.want(H6, rows)


@case
def title_and_meta(w):
    s, rows = w.sheet("Register"), sales(w.rnd, 20)
    s.merge(1, 1, 1, 6, "GANESH INDUSTRIES PVT LTD", bold=True)
    s.merge(2, 1, 2, 6, "Dispatch register")
    s.row(3, 1, ["Dept:", "Stores", None, "Incharge:", "Mr Patel"])
    s.table(5, 1, H6, rows)
    w.want(H6, rows)


@case
def meta_touching(w):
    s, rows = w.sheet("Register"), sales(w.rnd, 20)
    s.row(1, 1, ["Dept:", "Stores", None, "Incharge:", "Mr Patel"])
    s.table(2, 1, H6, rows, fill=None)
    w.want(H6, rows)


@case
def stacked_two(w):
    s, rnd = w.sheet("Metal"), w.rnd
    for c, h in ((1, "SR NO"), (2, "PARTY"), (9, "REMARK")):
        s.merge(1, c, 2, c, h, bold=True)
    s.merge(1, 3, 1, 5, "ISSUE", bold=True)
    s.merge(1, 6, 1, 8, "RECEIPT", bold=True)
    s.row(2, 3, ["GROSS", "NET", "FINE"] * 2, bold=True)
    rows = [[i + 1, rnd.choice(NAMES), *[round(rnd.uniform(1, 99), 3) for _ in range(6)], rnd.choice([None, None, "ok", "short"])] for i in range(15)]
    for i, r in enumerate(rows):
        s.row(3 + i, 1, r)
    w.want(["SR NO", "PARTY", "ISSUE / GROSS", "ISSUE / NET", "ISSUE / FINE", "RECEIPT / GROSS", "RECEIPT / NET", "RECEIPT / FINE", "REMARK"], rows)


@case
def stacked_three(w):
    s, rnd = w.sheet("Metal"), w.rnd
    s.merge(1, 1, 1, 10, "Stock book", bold=True)
    for c, h in ((1, "DATE"), (2, "LOT")):
        s.merge(2, c, 4, c, h, bold=True)
    s.merge(2, 3, 2, 6, "INWARD", bold=True)
    s.merge(2, 7, 2, 10, "OUTWARD", bold=True)
    for c in (3, 7):
        s.merge(3, c, 3, c + 1, "GOLD", bold=True)
        s.merge(3, c + 2, 3, c + 3, "SILVER", bold=True)
    s.row(4, 3, ["PCS", "WT"] * 4, bold=True)
    rows = [[D(2026, 5, 1) + DAY * i, f"L{i:03d}", *[x for _ in range(4) for x in (rnd.randint(1, 9), round(rnd.uniform(1, 9), 3))]] for i in range(18)]
    for i, r in enumerate(rows):
        s.row(5 + i, 1, r)
    w.want(["DATE", "LOT"] + [f"{a} / {b} / {c}" for a in ("INWARD", "OUTWARD") for b in ("GOLD", "SILVER") for c in ("PCS", "WT")], rows)


@case
def groups_unmerged(w):
    s, rnd = w.sheet("Data"), w.rnd
    s.row(1, 1, ["DATE", "PARTY", "GOLD", None, None, "SILVER", None, "REMARK"], bold=True, fill="FFFF00")
    s.row(2, 1, [None, None, "GROSS", "NET", "FINE", "GROSS", "NET", None], bold=True, fill="FFFF00")
    rows = [[D(2026, 5, 1) + DAY * i, rnd.choice(NAMES), *[round(rnd.uniform(1, 99), 2) for _ in range(5)], rnd.choice(["ok", None])] for i in range(12)]
    for i, r in enumerate(rows):
        s.row(3 + i, 1, r)
    w.want(["DATE", "PARTY", "GOLD / GROSS", "GOLD / NET", "GOLD / FINE", "SILVER / GROSS", "SILVER / NET", "REMARK"], rows)


@case
def units_and_counter_rows(w):
    s, rows = w.sheet("Form"), sales(w.rnd, 14)
    s.row(1, 1, H6, bold=True)
    s.row(2, 1, [1, 2, 3, 4, 5, 6])
    for i, r in enumerate(rows):
        s.row(3 + i, 1, r)
    w.want(H6, rows)


@case
def totals_everywhere(w):
    s, rnd = w.sheet("Sales"), w.rnd
    s.row(1, 1, H6 + ["AMOUNT"], bold=True)
    r, out, subs = 2, [], []
    for d in range(5):
        a = r
        for x in sales(rnd, rnd.randint(2, 6), D(2026, 7, 1) + DAY * d, 100 * d, 99):
            x.append(F(f"=E{r}*F{r}", round(x[4] * x[5], 2)))
            s.row(r, 1, x)
            out.append(x)
            r += 1
        q = [x for x in out if x[0] == D(2026, 7, 1) + DAY * d]
        s.row(r, 3, ["Sub Total", None, F(f"=SUM(E{a}:E{r - 1})", sum(x[4] for x in q)), None, F(f"=SUM(G{a}:G{r - 1})", sum(x[6].v for x in q))], bold=True)
        subs.append(r)
        r += 2
    s.row(r, 3, ["GRAND TOTAL", None, F("=" + "+".join(f"E{x}" for x in subs), sum(x[4] for x in out))], bold=True)
    w.want(H6 + ["AMOUNT"], out)


@case
def totals_as_values_no_label(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 16)
    e = s.table(1, 1, H6, rows)
    s.put(e, 5, sum(r[4] for r in rows), bold=True)
    w.want(H6, rows)


@case
def two_column_with_total(w):
    s, rnd = w.sheet("Stock"), w.rnd
    rows = [[n, rnd.randint(5, 900)] for n in ITEMS]
    e = s.table(3, 2, ["ITEM", "CLOSING QTY"], rows, fill=None)
    s.put(1, 2, "Closing stock")
    s.row(e, 2, ["TOTAL", sum(r[1] for r in rows)])
    w.want(["ITEM", "CLOSING QTY"], rows)


@case
def company_named_total(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 16)
    rows[3][2] = "Total Energy Ltd"
    rows[9][2] = "Total Care"
    s.table(1, 1, H6, rows)
    w.want(H6, rows)


@case
def blank_rows_between(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 24)
    s.row(2, 1, H6, bold=True)
    r = 3
    for i, x in enumerate(rows):
        if i and i % 5 == 0:
            r += w.rnd.randint(1, 2)
        s.row(r, 1, x)
        r += 1
    w.want(H6, rows)


@case
def side_notes(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 22)
    s.table(1, 1, H6, rows)
    s.put(4, 7, "party called")
    s.put(9, 9, "NOTE: rates revised from 8th")
    s.put(10, 9, "old rate +2%")
    s.put(15, 10, 45000)
    w.want(H6, rows)


@case
def footer_notes(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 15)
    e = s.table(1, 1, H6, rows)
    s.row(e, 1, ["Total", None, None, None, F(f"=SUM(E2:E{e - 1})", sum(r[4] for r in rows))], bold=True)
    s.put(e + 2, 1, "Note: rates are ex-godown")
    s.row(e + 4, 1, ["Prepared by", None, "Checked by", None, "Manager"])
    s.row(e + 5, 1, ["Ramesh", None, "Suresh"])
    w.want(H6, rows)


@case
def hidden_things(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 22)
    s.table(1, 1, H6, rows)
    s.ws.column_dimensions["C"].hidden = True
    for r in (4, 5, 6, 11):
        s.ws.row_dimensions[r].hidden = True
    w.want(H6, rows)


@case
def two_lists_side_by_side(w):
    s, rnd = w.sheet("Both"), w.rnd
    a = [[i + 1, rnd.choice(NAMES), rnd.randint(1, 50)] for i in range(12)]
    b = [[rnd.choice(MEN), rnd.randint(300, 900), rnd.choice(["A", "B"])] for _ in range(7)]
    s.put(1, 1, "Orders")
    s.put(1, 5, "Wages")
    s.table(2, 1, ["SR", "PARTY", "PCS"], a)
    s.table(2, 5, ["WORKER", "WAGE", "SHIFT"], b)
    w.want(["SR", "PARTY", "PCS"], a)
    w.want(["WORKER", "WAGE", "SHIFT"], b)


@case
def two_lists_stacked(w):
    s, rnd = w.sheet("Both"), w.rnd
    a, b = sales(rnd, 9), [[rnd.choice(MEN), rnd.randint(300, 900), rnd.choice(["A", "B"]), round(rnd.random() * 9, 1)] for _ in range(6)]
    s.put(1, 1, "DISPATCH")
    e = s.table(2, 1, H6, a)
    s.row(e, 1, ["TOTAL", None, None, None, sum(x[4] for x in a)])
    s.put(e + 2, 1, "WAGES")
    s.table(e + 3, 1, ["WORKER", "WAGE", "SHIFT", "HOURS"], b)
    w.want(H6, a)
    w.want(["WORKER", "WAGE", "SHIFT", "HOURS"], b)


@case
def three_lists_mixed(w):
    s, rnd = w.sheet("Floor"), w.rnd
    a = sales(rnd, 8)
    b = [[rnd.choice(MEN), rnd.randint(300, 900)] for _ in range(6)]
    c = [[f"MC-{i}", rnd.randint(1, 24), rnd.choice(["run", "stop"])] for i in range(9)]
    s.table(1, 1, H6, a)
    s.table(12, 1, ["WORKER", "WAGE"], b)
    s.table(12, 4, ["MACHINE", "HOURS", "STATE"], c)
    w.want(H6, a)
    w.want(["WORKER", "WAGE"], b)
    w.want(["MACHINE", "HOURS", "STATE"], c)


@case
def spacer_columns(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 18)
    at = [1, 2, 3, 5, 6, 8]
    for c, h in zip(at, H6):
        s.put(1, c, h, bold=True)
    for i, x in enumerate(rows):
        for c, v in zip(at, x):
            s.put(2 + i, c, v)
    w.want(H6, rows)


@case
def repeated_headings(w):
    s, rows = w.sheet("Print"), sales(w.rnd, 40)
    r = 1
    for i in range(0, 40, 10):
        s.row(r, 1, H6, bold=True)
        for x in rows[i:i + 10]:
            r += 1
            s.row(r, 1, x)
        r += 2
    w.want(H6, rows)


@case
def day_sections_with_heads(w):
    s, rnd, out = w.sheet("July"), w.rnd, []
    r = 1
    h = ["WORKER", "ITEM", "PCS", "REMARK"]
    for d in range(6):
        day = D(2026, 7, 1) + DAY * d
        s.put(r, 1, f"DATE: {day:%d/%m/%Y}", bold=True)
        rows = [[rnd.choice(MEN), rnd.choice(ITEMS), rnd.randint(1, 90), rnd.choice([None, "ok"])] for _ in range(rnd.randint(3, 6))]
        e = s.table(r + 1, 1, h, rows)
        s.row(e, 1, ["Total", None, sum(x[2] for x in rows)], bold=True)
        out += [x + [day, D(2026, 7, 1)] for x in rows]
        r = e + 2
    w.want(h + ["Date", "Month"], out)


@case
def day_sections_one_head(w):
    s, rnd, out = w.sheet("Work"), w.rnd, []
    h = ["WORKER", "ITEM", "PCS", "WT"]
    s.row(1, 1, h, bold=True, fill="CCCCCC")
    r = 2
    for d in range(6):
        day = D(2026, 7, 1) + DAY * d
        s.merge(r, 1, r, 4, day, bold=True)
        for _ in range(rnd.randint(3, 6)):
            r += 1
            x = [rnd.choice(MEN), rnd.choice(ITEMS), rnd.randint(1, 90), round(rnd.random() * 9, 2)]
            s.row(r, 1, x)
            out.append(x + [day])
        r += 1
    w.want(h + ["Date"], out)


@case
def party_sections(w):
    s, rnd, out = w.sheet("Outstanding"), w.rnd, []
    h = ["BILL NO", "BILL DATE", "AMOUNT", "DAYS"]
    s.put(1, 1, "Outstanding list")
    s.row(3, 1, h, bold=True)
    r = 4
    for p in NAMES[:5]:
        s.put(r, 1, p, bold=True)
        rows = [[f"B{rnd.randint(1000, 9999)}", D(2026, 6, 1) + DAY * rnd.randint(0, 30), rnd.randint(100, 90000), rnd.randint(1, 90)] for _ in range(rnd.randint(2, 5))]
        for x in rows:
            r += 1
            s.row(r, 1, x)
            out.append(x + [p])
        r += 1
        s.row(r, 1, ["Total", None, sum(x[2] for x in rows)], bold=True)
        r += 1
    w.want(h + ["Section"], out)


@case
def merged_down(w):
    s, rnd, out = w.sheet("Bills"), w.rnd, []
    h = ["BILL NO", "PARTY", "ITEM", "QTY", "RATE"]
    s.row(1, 1, h, bold=True)
    r = 2
    for b in range(8):
        n, p, no = rnd.randint(1, 4), rnd.choice(NAMES), f"B{b + 1:03d}"
        for k in range(n):
            x = [rnd.choice(ITEMS), rnd.randint(1, 99), round(rnd.random() * 90, 2)]
            s.row(r + k, 3, x)
            out.append([no, p] + x)
        if n > 1:
            s.merge(r, 1, r + n - 1, 1, no)
            s.merge(r, 2, r + n - 1, 2, p)
        else:
            s.row(r, 1, [no, p])
        r += n
    w.want(h, out)


@case
def date_first_row_only(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 24, per=5)
    s.row(1, 1, H6, bold=True)
    last = None
    for i, x in enumerate(rows):
        s.row(2 + i, 1, [x[0] if x[0] != last else None] + x[1:])
        last = x[0]
    w.want(H6, rows)


@case
def numbers_as_text(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 20)
    shown = [[f"{x[0]:%d/%m/%Y}", x[1], x[2], x[3], f"{x[4]:,}", f"{x[5]:.2f}"] for x in rows]
    s.table(1, 1, H6, shown)
    w.want(H6, rows)


@case
def codes_with_zeros(w):
    s, rnd = w.sheet("Codes"), w.rnd
    rows = [[f"{rnd.randint(1, 9999):06d}", rnd.choice(ITEMS), rnd.randint(1, 9), rnd.choice(["-", "NIL", 4, 7, 12])] for _ in range(20)]
    s.table(1, 1, ["CODE", "ITEM", "BIN", "SHORT"], rows)
    w.want(["CODE", "ITEM", "BIN", "SHORT"], [x[:3] + [None if isinstance(x[3], str) else x[3]] for x in rows])


@case
def american_dates(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 30, per=1)
    s.table(1, 1, H6, [[f"{x[0]:%m/%d/%Y}"] + x[1:] for x in rows])
    w.want(H6, rows)


@case
def dates_all_ways(w):
    s, rnd = w.sheet("Log"), w.rnd
    rows, f = [], ["{:%d/%m/%Y}", "{:%d-%m-%Y}", "{:%d.%m.%y}", "{:%d-%b-%y}", "{:%d %B %Y}", "{:%Y-%m-%d}"]
    s.row(1, 1, ["ENTRY DATE", "NAME", "HOURS"], bold=True)
    for i in range(18):
        d = D(2026, 7, 1) + DAY * i
        x = [rnd.choice(MEN), rnd.randint(1, 12)]
        s.row(2 + i, 1, [d if i % 3 == 0 else f[i % len(f)].format(d)] + x)
        rows.append([d] + x)
    w.want(["ENTRY DATE", "NAME", "HOURS"], rows)


@case
def prefilled_serials_and_formulas(w):
    s, rnd = w.sheet("Form"), w.rnd
    h = ["SR", "PARTY", "QTY", "RATE", "AMOUNT"]
    s.row(1, 1, h, bold=True)
    rows = []
    for i in range(60):
        r = 2 + i
        if i < 17:
            q, t = rnd.randint(1, 50), rnd.randint(2, 40)
            x = [i + 1, rnd.choice(NAMES), q, t, F(f"=C{r}*D{r}", q * t)]
            rows.append(x)
        else:
            x = [i + 1, None, None, None, F(f"=C{r}*D{r}", 0)]
        s.row(r, 1, x)
    w.want(h, rows)


@case
def excel_table_and_filter(w):
    s, rows = w.sheet("Data"), sales(w.rnd, 15)
    s.put(1, 2, "Rates below include tax, see the note")
    e = s.table(4, 2, H6, rows, bold=False, fill=None)
    s.ws.add_table(Table(displayName="Sales", ref=f"B4:G{e - 1}"))
    w.want(H6, rows)


@case
def all_text_list(w):
    s, rnd = w.sheet("Contacts"), w.rnd
    rows = [[n, rnd.choice(["Surat", "Rajkot", "Pune"]), rnd.choice(MEN), rnd.choice(["GST", "URD"])] for n in NAMES]
    s.table(1, 1, ["PARTY", "CITY", "CONTACT", "TAX"], rows)
    w.want(["PARTY", "CITY", "CONTACT", "TAX"], rows)


@case
def all_text_two_heads(w):
    s, rnd = w.sheet("Contacts"), w.rnd
    s.merge(1, 1, 2, 1, "PARTY", bold=True, fill="EEEEEE")
    s.merge(1, 2, 1, 3, "OFFICE", bold=True, fill="EEEEEE")
    s.merge(1, 4, 1, 5, "FACTORY", bold=True, fill="EEEEEE")
    s.row(2, 2, ["CITY", "CONTACT"] * 2, bold=True, fill="EEEEEE")
    rows = [[n, rnd.choice(["Surat", "Rajkot"]), rnd.choice(MEN), rnd.choice(["Vapi", "Morbi"]), rnd.choice(MEN)] for n in NAMES]
    for i, x in enumerate(rows):
        s.row(3 + i, 1, x)
    w.want(["PARTY", "OFFICE / CITY", "OFFICE / CONTACT", "FACTORY / CITY", "FACTORY / CONTACT"], rows)


@case
def unnamed_column(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 16)
    s.table(1, 1, H6[:3] + [None] + H6[4:], rows)
    w.want(H6[:3] + ["Column D"] + H6[4:], rows)


@case
def doubled_heading(w):
    s, rnd = w.sheet("Wt"), w.rnd
    rows = [[i + 1, rnd.choice(MEN), rnd.randint(1, 99), rnd.randint(1, 99)] for i in range(12)]
    s.table(1, 1, ["SR", "NAME", "WT", "WT"], rows)
    w.want(["SR", "NAME", "WT", "WT (2)"], rows)


@case
def sizes_across_stay_a_list(w):
    s, rnd = w.sheet("Cutting"), w.rnd
    h = ["DATE", "STYLE", 6, 7, 8, 9, 10, "TOTAL"]
    s.row(1, 1, h, bold=True)
    rows = []
    for i in range(14):
        q = [rnd.randint(0, 9) for _ in range(5)]
        x = [D(2026, 7, 1) + DAY * i, f"ST{rnd.randint(1, 9)}", *q, F(f"=SUM(C{i + 2}:G{i + 2})", sum(q))]
        s.row(2 + i, 1, x)
        rows.append(x)
    w.want([str(x) for x in h], rows)


@case
def opening_closing_dates_stay_a_list(w):
    s, rnd = w.sheet("Sheet1"), w.rnd
    h = ["ITEM", "GROUP", "Stock 01/07/2026", "IN", "OUT", "Stock 31/07/2026"]
    rows = [[n, rnd.choice("AB"), rnd.randint(1, 99), rnd.randint(1, 99), rnd.randint(1, 99), rnd.randint(1, 99)] for n in ITEMS]
    s.table(1, 1, h, rows)
    w.want(h, rows)


@case
def empty_list_ready_to_fill(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 10)
    s.table(1, 1, H6, rows)
    w.sheet("New").table(1, 1, ["DATE", "MACHINE", "REASON", "MINUTES"], [])
    w.want(H6, rows)
    w.want(["DATE", "MACHINE", "REASON", "MINUTES"], [])


# ---------------------------------------------------------------- sheets that belong together
@case
def month_sheets(w):
    out = []
    for m in (7, 8, 9):
        rows = sales(w.rnd, 20, D(2026, m, 1), m * 100)
        s = w.sheet(f"{MON[m - 1]} 26")
        s.put(1, 1, f"DISPATCH - {FULL[m - 1]} 2026")
        s.table(3, 1, H6, rows)
        out += [x + [D(2026, m, 1)] for x in rows]
    w.want(H6 + ["Month"], out)


@case
def month_sheets_headings_drift(w):
    out = []
    heads = [["DATE", "CHALLAN NO", "PARTY", "ITEM", "QTY", "RATE"], ["DATE", "CHALLAN NO.", "PARTY NAME", "ITEM", "Quantity", "RATE"], ["Date", "Challan No", "PARTY", "ITEM ", "QTY", "RATE"],
             ["DATE", "CHALAN NO", "PARTY", "ITEM", "QTY", "RATE"]]
    for m, h in zip((4, 5, 6, 7), heads):
        rows = sales(w.rnd, 15, D(2026, m, 1), m * 100)
        w.sheet(FULL[m - 1]).table(1 + m % 2, 1, h, rows)
        out += [x + [D(2026, m, 1)] for x in rows]
    w.want(H6 + ["Month"], out)


@case
def month_sheets_new_column(w):
    out = []
    for m in (4, 5, 6):
        rows = sales(w.rnd, 15, D(2026, m, 1), m * 100)
        h = list(H6)
        if m == 6:
            h.insert(3, "TRUCK")
            shown = [x[:3] + [f"GJ{x[4]}"] + x[3:] for x in rows]
        else:
            shown = rows
        w.sheet(f"{FULL[m - 1].upper()}-2026").table(1, 1, h, shown)
        out += [x[:3] + [f"GJ{x[4]}" if m == 6 else None] + x[3:] + [D(2026, m, 1)] for x in rows]
    w.want(H6[:3] + ["TRUCK"] + H6[3:] + ["Month"], out)


@case
def month_sheets_day_numbers(w):
    out = []
    for m in (11, 12, 1):
        y = 2026 if m > 6 else 2027
        rows = sales(w.rnd, 25, D(y, m, 1), m * 100)
        w.sheet(MON[m - 1].upper()).table(3, 1, H6, [[x[0].day] + x[1:] for x in rows])
        out += [x + [D(y, m, 1)] for x in rows]
    w.books[0] = (w.name + " 2026-27.xlsx", *w.books[0][1:])
    w.want(H6 + ["Month"], out)


@case
def two_families(w):
    a, b = [], []
    for m in (7, 8):
        r1, r2 = sales(w.rnd, 9, D(2026, m, 1)), [[D(2026, m, 1) + DAY * i, w.rnd.choice(NAMES), w.rnd.randint(1, 9), "torn"] for i in range(6)]
        w.sheet(f"Sales {MON[m - 1]} 2026").table(1, 1, H6, r1)
        w.sheet(f"Returns {MON[m - 1]} 2026").table(1, 1, ["DATE", "PARTY", "PCS", "REASON"], r2)
        a += [x + [D(2026, m, 1)] for x in r1]
        b += [x + [D(2026, m, 1)] for x in r2]
    w.want(H6 + ["Month"], a)
    w.want(["DATE", "PARTY", "PCS", "REASON", "Month"], b)


@case
def branches_are_not_joined(w):
    for n in ("Surat", "Mumbai"):
        rows = sales(w.rnd, 9)
        w.sheet(n).table(1, 1, H6, rows)
        w.want(H6, rows)


@case
def day_sheets(w):
    out, h = [], ["WORKER", "ITEM", "PCS", "REMARK"]
    for d in range(1, 13):
        rows = [[w.rnd.choice(MEN), w.rnd.choice(ITEMS), w.rnd.randint(1, 90), w.rnd.choice([None, "ok"])] for _ in range(6)]
        s = w.sheet(f"{d:02d}-07-2026")
        e = s.table(2, 1, h, rows)
        s.row(e, 1, ["TOTAL", None, sum(x[2] for x in rows)])
        out += [x + [D(2026, 7, d)] for x in rows]
    w.want(h + ["Date"], out)


@case
def day_sheets_bare_numbers(w):
    out, h = [], ["WORKER", "ITEM", "PCS"]
    for d in range(1, 11):
        rows = [[w.rnd.choice(MEN), w.rnd.choice(ITEMS), w.rnd.randint(1, 90)] for _ in range(5)]
        w.sheet(str(d)).table(1, 1, h, rows)
        out += [x + [D(2026, 7, d)] for x in rows]
    w.books[0] = ("Production July 2026.xlsx", *w.books[0][1:])
    w.want(h + ["Date"], out)


@case
def week_sheets(w):
    out, h = [], ["WORKER", "ITEM", "PCS"]
    for k in range(4):
        a = D(2026, 7, 6) + DAY * 7 * k
        rows = [[w.rnd.choice(MEN), w.rnd.choice(ITEMS), w.rnd.randint(1, 90)] for _ in range(8)]
        w.sheet(f"Week {a.isocalendar()[1]}").table(1, 1, h, rows)
        out += [x + [a] for x in rows]
    w.books[0] = ("Weekly work 2026.xlsx", *w.books[0][1:])
    w.want(h + ["Week"], out)


@case
def day_in_title_only(w):
    out, h = [], ["WORKER", "ITEM", "PCS"]
    for d in range(3):
        s = w.sheet(f"Sheet{d + 1}")
        rows = [[w.rnd.choice(MEN), w.rnd.choice(ITEMS), w.rnd.randint(1, 90)] for _ in range(5)]
        s.put(1, 1, "Daily work"), s.put(1, 3, D(2026, 7, 1 + d))
        s.table(3, 1, h, rows)
        w.want(h + ["Date"], [x + [D(2026, 7, 1 + d)] for x in rows])


@case
def file_per_month(w):
    out = []
    w.books.clear()
    for m in (7, 8, 9):
        w.new(f"Dispatch {MON[m - 1]} 2026.xlsx")
        rows = sales(w.rnd, 11, D(2026, m, 1), m * 100)
        w.sheet("Sheet1").table(1, 1, H6, rows)
        out += rows
    w.want(H6, out)


# ---------------------------------------------------------------- days across
def grid(w, s, top, days, head, measures=("IN", "OUT"), ents=MEN, extra=True, merged=True, sums=True):
    """One block of measures per day, the day over it. Returns the straight rows."""
    rnd, out = w.rnd, []
    k = len(measures)
    s.merge(top, 1, top + 1, 1, "CODE", bold=True)
    s.merge(top, 2, top + 1, 2, "NAME", bold=True)
    for i, d in enumerate(days):
        c = 3 + i * k
        if merged and k > 1:
            s.merge(top, c, top, c + k - 1, head(d), bold=True)
        else:
            s.put(top, c, head(d), bold=True)
        s.row(top + 1, c, measures, bold=True)
    end = 3 + len(days) * k
    if sums:
        s.merge(top, end, top + 1, end, "TOTAL", bold=True)
    for j, e in enumerate(ents):
        r = top + 2 + j
        s.row(r, 1, [f"W{j + 1:02d}", e])
        tot = 0
        for i, d in enumerate(days):
            if rnd.random() < .15 or d.weekday() == 6:
                continue
            v = [round(rnd.uniform(1, 50), 2) for _ in measures]
            s.row(r, 3 + i * k, v)
            tot += v[0]
            out.append([f"W{j + 1:02d}", e, d] + v)
        if sums:
            s.put(r, end, F(f"=SUM(C{r}:{L(end - 1)}{r})", round(tot, 2)))
    r = top + 2 + len(ents)
    s.put(r, 2, "TOTAL", bold=True)
    for c in range(3, end):
        s.put(r, c, F(f"=SUM({L(c)}{top + 2}:{L(c)}{r - 1})", 1))
    return out


def cross_case(name, head, sheet="Jul 2026", file=None, **k):
    def f(w):
        s = w.sheet(sheet)
        s.put(1, 1, "Daily issue and receipt")
        out = grid(w, s, 3, list(month_days(2026, 7)), head, **k)
        if file:
            w.books[0] = (file, *w.books[0][1:])
        w.want(["CODE", "NAME", "Date"] + list(k.get("measures", ("IN", "OUT"))), out)

    f.__name__ = name
    CASES.append(f)


cross_case("cross_real_dates", lambda d: d)
cross_case("cross_day_numbers", lambda d: d.day)
cross_case("cross_day_text", lambda d: str(d.day))
cross_case("cross_day_month", lambda d: f"{d:%d/%m}")
cross_case("cross_weekday", lambda d: f"{d:%a} {d.day} {d:%b}")
cross_case("cross_day_word", lambda d: f"Day {d.day}")
cross_case("cross_ordinal", lambda d: f"{d.day}{'st' if d.day in (1, 21, 31) else 'th'} July")
cross_case("cross_unmerged_days", lambda d: d, merged=False)
cross_case("cross_no_totals", lambda d: f"{d:%d-%m-%Y}", sums=False, measures=("GROSS WT", "NET WT", "LOSS"))
cross_case("cross_month_in_file", lambda d: d.day, sheet="Sheet1", file="Issue July 2026.xlsx")


@case
def cross_three_months(w):
    out = []
    for m in (7, 8, 9):
        s = w.sheet(FULL[m - 1].upper())
        s.put(1, 1, "Dust")
        out += grid(w, s, 3 + m % 2, list(month_days(2026, m)), lambda d: d.day if m != 8 else d, ents=MEN[:12 - (m % 3)])
    w.books[0] = ("Dust 2026.xlsx", *w.books[0][1:])
    w.want(["CODE", "NAME", "Date", "IN", "OUT"], out)


@case
def cross_status_column_each_day(w):
    s, rnd, out = w.sheet("Orders"), w.rnd, []
    days = [d for d in (D(2026, 7, 6) + DAY * i for i in range(20)) if d.weekday() < 6]
    s.row(1, 1, ["BAG", "PARTY", "DUE", "PCS"], bold=True)
    for i, d in enumerate(days):
        s.put(1, 5 + i, d, bold=True, fmt="dd-mmm")
    for j in range(25):
        b = [f"{5000 + j}/26", rnd.choice(NAMES), D(2026, 8, 1) + DAY * rnd.randint(0, 20), rnd.randint(1, 9)]
        s.row(2 + j, 1, b)
        a = rnd.randint(0, 8)
        for i, d in enumerate(days):
            if a <= i <= a + 6:
                v = rnd.choice(["FILING", "SETTING", "POLISH", "QC"])
                s.put(2 + j, 5 + i, v)
                out.append(b + [d, v])
    w.want(["BAG", "PARTY", "DUE", "PCS", "Date", "Status"], out)


@case
def cross_group_over_days(w):
    s, rnd, out = w.sheet("Aug 26"), w.rnd, []
    days = list(month_days(2026, 8))
    s.merge(1, 1, 2, 1, "MACHINE", bold=True)
    s.merge(1, 2, 1, 32, "PRODUCTION", bold=True)
    s.merge(1, 33, 1, 63, "REJECTION", bold=True)
    s.row(2, 2, [d.day for d in days] * 2, bold=True)
    for j in range(8):
        s.put(3 + j, 1, f"MC-{j + 1}")
        for i, d in enumerate(days):
            v = [rnd.randint(50, 99), rnd.randint(1, 9)]
            s.put(3 + j, 2 + i, v[0])
            s.put(3 + j, 33 + i, v[1])
            out.append([f"MC-{j + 1}", d] + v)
    w.want(["MACHINE", "Date", "PRODUCTION", "REJECTION"], out)


@case
def cross_weekday_row(w):
    s, rnd, out = w.sheet("Sep 2026"), w.rnd, []
    days = list(month_days(2026, 9))
    s.row(2, 1, ["EMP NO", "NAME"] + [d.day for d in days] + ["PRESENT", "ABSENT"], bold=True)
    s.row(3, 3, [f"{d:%a}" for d in days])
    for j, m in enumerate(MEN):
        v = ["WO" if d.weekday() == 6 else rnd.choice("PPPPA") for d in days]
        s.row(4 + j, 1, [f"{j + 1:04d}", m] + v + [F(f'=COUNTIF(C{4 + j}:AF{4 + j},"P")', v.count("P")), F(f'=COUNTIF(C{4 + j}:AF{4 + j},"A")', v.count("A"))])
        out += [[f"{j + 1:04d}", m, d, x] for d, x in zip(days, v)]
    w.want(["EMP NO", "NAME", "Date", "Status"], out)


@case
def cross_months_across(w):
    s, rnd, out = w.sheet("Yearly"), w.rnd, []
    ms = [(2026, m) for m in range(4, 13)] + [(2027, m) for m in range(1, 4)]
    s.put(1, 1, "Sales by party 2026-27")
    s.row(3, 1, ["PARTY", "CITY"] + [f"{MON[m - 1]}-{y % 100}" for y, m in ms] + ["TOTAL"], bold=True)
    for j, n in enumerate(NAMES):
        v = [rnd.randint(100, 999) for _ in ms]
        c = rnd.choice(["Surat", "Pune"])
        s.row(4 + j, 1, [n, c] + v + [F(f"=SUM(C{4 + j}:N{4 + j})", sum(v))])
        out += [[n, c, D(y, m, 1), x] for (y, m), x in zip(ms, v)]
    w.want(["PARTY", "CITY", "Month", "Value"], out)


@case
def cross_two_months_one_sheet(w):
    s, rnd, out = w.sheet("Dust"), w.rnd, []
    days = list(month_days(2026, 7)) + list(month_days(2026, 8))
    s.merge(1, 1, 2, 1, "WORKER", bold=True)
    s.merge(1, 2, 1, 32, "JULY 2026", bold=True)
    s.merge(1, 33, 1, 63, "AUGUST 2026", bold=True)
    s.row(2, 2, [d.day for d in days], bold=True)
    for j, m in enumerate(MEN):
        s.put(3 + j, 1, m)
        for i, d in enumerate(days):
            v = round(rnd.random() * 5, 2)
            s.put(3 + j, 2 + i, v)
            out.append([m, d, v])
    w.want(["WORKER", "Date", "Value"], out)


@case
def cross_months_stacked(w):
    s, out, r = w.sheet("Dust"), [], 1
    for m in (7, 8):
        s.put(r, 1, f"{FULL[m - 1]} 2026", bold=True)
        out += grid(w, s, r + 1, list(month_days(2026, m)), lambda d: d.day, ents=MEN[:6])
        r += 12
    w.want(["CODE", "NAME", "Date", "IN", "OUT"], out)


@case
def cross_payroll_month(w):
    s, rnd, out = w.sheet("July 2026"), w.rnd, []
    days = [D(2026, 6, 26) + DAY * i for i in range(30)]
    s.row(1, 1, ["NAME"] + [d.day for d in days], bold=True)
    for j, m in enumerate(MEN):
        v = [rnd.randint(4, 12) for _ in days]
        s.row(2 + j, 1, [m] + v)
        out += [[m, d, x] for d, x in zip(days, v)]
    w.want(["NAME", "Date", "Value"], out)


@case
def groups_across_days_down(w):
    s, rnd, out = w.sheet("Aug 2026"), w.rnd, []
    g = ["NORTH", "SOUTH", "EAST", "WEST"]
    s.merge(1, 1, 2, 1, "DATE", bold=True)
    for i, x in enumerate(g):
        s.merge(1, 2 + 3 * i, 1, 4 + 3 * i, x, bold=True)
        s.row(2, 2 + 3 * i, ["IN", "OUT", "CLOSING"], bold=True)
    for j, d in enumerate(month_days(2026, 8)):
        s.put(3 + j, 1, d)
        for i, x in enumerate(g):
            v = [rnd.randint(0, 9) for _ in range(3)]
            s.row(3 + j, 2 + 3 * i, v)
            out.append([d, x] + v + [D(2026, 8, 1)])
    w.want(["DATE", "Group", "IN", "OUT", "CLOSING", "Month"], out)


# ---------------------------------------------------------------- odd files
@case
def date_1904(w):
    rows = sales(w.rnd, 9)
    w.wb.epoch = openpyxl.utils.datetime.CALENDAR_MAC_1904
    w.sheet("Sheet1").table(1, 1, H6, rows)
    w.want(H6, rows)


@case
def array_formula(w):
    s, rnd = w.sheet("Sheet1"), w.rnd
    rows = [[rnd.choice(NAMES), rnd.randint(1, 9), rnd.randint(1, 9)] for _ in range(8)]
    s.table(1, 1, ["PARTY", "QTY", "RATE", "AMOUNT"], rows)
    s.ws["D2"] = ArrayFormula("D2:D9", "=B2:B9*C2:C9")
    s.w.cache[("Sheet1", "D2")] = rows[0][1] * rows[0][2]
    for i, x in enumerate(rows[1:], 3):
        s.put(i, 4, x[1] * x[2])
    w.want(["PARTY", "QTY", "RATE", "AMOUNT"], [x + [x[1] * x[2]] for x in rows])


@case
def far_from_the_corner(w):
    s, rows = w.sheet("Sheet1"), sales(w.rnd, 9)
    s.put(2, 40, "x")
    s.table(30, 12, H6, rows)
    w.want(H6, rows)


@case
def helper_sheets(w):
    s, rows = w.sheet("Sales"), sales(w.rnd, 30)
    s.table(1, 1, H6, rows)
    h = w.sheet("Lists")
    h.row(1, 1, ["PARTY", "ITEM"], bold=True)
    for i, n in enumerate(NAMES):
        h.put(2 + i, 1, n)
    for i, n in enumerate(ITEMS):
        h.put(2 + i, 2, n)
    h.ws.sheet_state = "hidden"
    w.want(H6, rows)
    w.want(["PARTY", "ITEM"], [[n, ITEMS[i] if i < len(ITEMS) else None] for i, n in enumerate(NAMES)])


if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    only = sys.argv[2:]
    for i, f in enumerate(CASES):
        if only and f.__name__ not in only:
            continue
        w = W(f.__name__, random.Random(1000 + i))
        f(w)
        w.save(out)
    print(len(CASES), "cases")
