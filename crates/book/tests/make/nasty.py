"""More layouts, worse ones, and random mixtures: python3 nasty.py <out folder> [number of random books] [first seed]."""
import random
import sys

import make
from make import *

make.CASES = CASES = []
case = lambda f: (CASES.append(f), f)[1]


@case
def heading_after_long_preamble(w):
    s, rows = w.sheet("Sheet1"), sales(w.rnd, 20)
    s.put(1, 1, "MAHAVIR STEEL")
    s.put(2, 1, "Plot 14/7, GIDC, Vapi - 396195")
    s.put(3, 1, "Phone 0260-2400000")
    s.row(4, 1, ["From", D(2026, 7, 1), "To", D(2026, 7, 31)])
    s.table(6, 1, H6, rows, fill=None, bold=False)
    w.want(H6, rows)


@case
def total_on_top(w):
    s, rows = w.sheet("Sheet1"), sales(w.rnd, 20)
    s.put(1, 1, "Sales")
    s.row(2, 4, ["TOTAL", F("=SUM(E4:E200)", sum(x[4] for x in rows))], bold=True)
    s.table(3, 1, H6, rows)
    w.want(H6, rows)


@case
def total_between_heading_and_rows(w):
    s, rows = w.sheet("Sheet1"), sales(w.rnd, 20)
    s.row(1, 1, H6, bold=True)
    s.row(2, 4, ["TOTAL", F("=SUBTOTAL(9,E3:E200)", sum(x[4] for x in rows))], bold=True)
    for i, x in enumerate(rows):
        s.row(3 + i, 1, x)
    w.want(H6, rows)


@case
def heading_in_two_lines(w):
    s, rnd = w.sheet("Sheet1"), w.rnd
    s.row(1, 1, ["CHALLAN", "PARTY", "GROSS", "NET", "RATE"], bold=True)
    s.row(2, 1, ["NO", "NAME", "WT", "WT", "PER KG"], bold=True)
    rows = [[100 + i, rnd.choice(NAMES), round(rnd.random() * 90, 3), round(rnd.random() * 90, 3), rnd.randint(5, 9)] for i in range(12)]
    for i, x in enumerate(rows):
        s.row(3 + i, 1, x)
    w.want(["CHALLAN / NO", "PARTY / NAME", "GROSS / WT", "NET / WT", "RATE / PER KG"], rows)


@case
def units_row(w):
    s, rnd = w.sheet("Sheet1"), w.rnd
    s.row(1, 1, ["HEAT NO", "TEMP", "WEIGHT", "TIME"], bold=True)
    s.row(2, 2, ["deg C", "kg", "min"])
    rows = [[f"H{i:03d}", rnd.randint(900, 1100), rnd.randint(50, 99), rnd.randint(5, 9)] for i in range(12)]
    for i, x in enumerate(rows):
        s.row(3 + i, 1, x)
    w.want(["HEAT NO", "TEMP / deg C", "WEIGHT / kg", "TIME / min"], rows)


@case
def bold_first_column(w):
    s, rnd = w.sheet("Sheet1"), w.rnd
    h = ["ITEM", "OPENING", "IN", "OUT", "CLOSING"]
    s.row(1, 1, h, bold=True)
    rows = []
    for i, n in enumerate(ITEMS):
        a, b, c = (rnd.randint(1, 99) for _ in range(3))
        rows.append([n, a, b, c, F(f"=B{i + 2}+C{i + 2}-D{i + 2}", a + b - c)])
        s.row(i + 2, 1, rows[-1])
        s.put(i + 2, 1, n, bold=True, fill="FFFF00")
    w.want(h, rows)


@case
def coloured_records(w):
    s, rows = w.sheet("Sheet1"), sales(w.rnd, 20)
    s.table(1, 1, H6, rows)
    for r in (4, 5, 9, 14):
        for c in range(1, 7):
            s.ws.cell(r, c).fill = PatternFill("solid", fgColor="FF9999")
            s.ws.cell(r, c).font = Font(bold=True)
    w.want(H6, rows)


@case
def row_of_words(w):
    """A cancelled record: words where numbers belong."""
    s, rows = w.sheet("Sheet1"), sales(w.rnd, 20)
    rows[7][3:] = ["CANCELLED", None, None]
    rows[12][2:] = ["CANCELLED", None, None, None]
    s.table(1, 1, H6, rows)
    w.want(H6, rows)


@case
def sparse_columns(w):
    s, rnd = w.sheet("Sheet1"), w.rnd
    h = ["DATE", "PARTY", "ORDER", "DESIGN", "SIZE", "DUE", "DONE", "NOTE"]
    rows = [[D(2026, 7, 1) + DAY * i, rnd.choice(NAMES), f"O{i}"] + [rnd.choice([None, None, None, rnd.randint(1, 9)]) for _ in range(4)] + [rnd.choice([None] * 6 + ["urgent"])] for i in range(30)]
    s.table(1, 1, h, rows)
    w.want(h, rows)


@case
def last_rows_half_filled(w):
    s, rows = w.sheet("Sheet1"), sales(w.rnd, 25)
    rows[-1][3:] = [None, None, None]
    rows[-2][4:] = [None, None]
    s.table(1, 1, H6, rows)
    w.want(H6, rows)


@case
def summary_block_below(w):
    s, rows = w.sheet("Sheet1"), sales(w.rnd, 25)
    e = s.table(1, 1, H6, rows)
    s.row(e, 1, ["TOTAL", None, None, None, F(f"=SUM(E2:E{e - 1})", sum(x[4] for x in rows))], bold=True)
    for i, n in enumerate(ITEMS):
        s.put(e + 3 + i, 4, n)
        s.put(e + 3 + i, 5, F(f'=SUMIF(D2:D{e - 1},D{e + 3 + i},E2:E{e - 1})', sum(x[4] for x in rows if x[3] == n)))
    w.want(H6, rows)


@case
def list_right_of_list_later_start(w):
    s, rnd = w.sheet("Sheet1"), w.rnd
    a, b = sales(rnd, 25), [[n, rnd.randint(1, 99)] for n in ITEMS]
    s.table(2, 1, H6, a)
    s.table(8, 9, ["ITEM", "TOTAL PCS"], b)
    w.want(H6, a)
    w.want(["ITEM", "TOTAL PCS"], b)


@case
def ledger(w):
    s, rnd = w.sheet("Ledger"), w.rnd
    h = ["DATE", "PARTICULARS", "VCH NO", "DEBIT", "CREDIT", "BALANCE"]
    s.put(1, 1, "Asha Textiles")
    s.row(3, 1, h, bold=True)
    s.row(4, 1, [D(2026, 4, 1), "Opening Balance", None, None, None, 5000])
    bal, rows = 5000, []
    for i in range(18):
        r, dr = 5 + i, rnd.random() < .5
        a = rnd.randint(100, 9000)
        bal += a if dr else -a
        rows.append([D(2026, 4, 2) + DAY * i, rnd.choice(["Sales", "Bank", "Cash"]), 100 + i, a if dr else None, None if dr else a, F(f"=F{r - 1}+D{r}-E{r}", bal)])
        s.row(r, 1, rows[-1])
    s.row(24, 2, ["Closing Balance", None, None, None, F("=F22", bal)], bold=True)
    w.want(h, rows)


@case
def mixed_text_and_real_dates(w):
    s, rows = w.sheet("Sheet1"), sales(w.rnd, 60)
    s.table(1, 1, H6, [[x[0] if x[0].day <= 12 else f"{x[0]:%d/%m/%Y}"] + x[1:] for x in rows])
    w.want(H6, rows)


@case
def date_time_and_clock(w):
    s, rnd = w.sheet("Gate"), w.rnd
    h = ["IN TIME", "VEHICLE", "OUT", "DRIVER"]
    s.row(1, 1, h, bold=True)
    rows = []
    for i in range(14):
        t = dt.datetime(2026, 7, 1, 9, 0) + dt.timedelta(minutes=137 * i)
        o = (t + dt.timedelta(minutes=95)).time().replace(second=0)
        x = [t, f"GJ 05 AB {1000 + i}", o, rnd.choice(MEN)]
        s.row(2 + i, 1, x)
        s.ws.cell(2 + i, 3).number_format = "hh:mm"
        rows.append([t, x[1], f"{o:%H:%M}", x[3]])
    w.want(h, rows)


@case
def percent_columns(w):
    s, rnd = w.sheet("Sheet1"), w.rnd
    rows = [[f"L{i}", rnd.randint(1, 99), rnd.randint(1, 99) / 100, f"{rnd.randint(1, 99)}%"] for i in range(10)]
    s.table(1, 1, ["LOT", "PCS", "LOSS", "YIELD"], rows, fmts={2: "0.00%"})
    w.want(["LOT", "PCS", "LOSS", "YIELD"], [x[:3] + [int(x[3][:-1]) / 100] for x in rows])


@case
def quarter_sheets_not_periods(w):
    for n in ("Sheet1", "Sheet2"):
        rows = sales(w.rnd, 9)
        w.sheet(n).table(1, 1, H6, rows)
        w.want(H6, rows)


@case
def month_sheets_and_summary(w):
    out = []
    s = w.sheet("SUMMARY")
    s.row(1, 1, ["MONTH", "QTY", "AMOUNT"], bold=True)
    q = []
    for i, m in enumerate((4, 5, 6, 7)):
        rows = sales(w.rnd, 18, D(2026, m, 1), 100 * m)
        w.sheet(f"{MON[m - 1]}'26").table(2, 1, H6, rows)
        out += [x + [D(2026, m, 1)] for x in rows]
        q.append([FULL[m - 1], sum(x[4] for x in rows), round(sum(x[4] * x[5] for x in rows), 2)])
        s.row(2 + i, 1, [q[-1][0], F(f"=SUM('{MON[m - 1]}''26'!E:E)", q[-1][1]), q[-1][2]])
    w.want(H6 + ["Month"], out)
    w.want(["MONTH", "QTY", "AMOUNT"], q)


@case
def month_sheets_one_empty(w):
    out = []
    for m in (4, 5, 6, 7):
        rows = sales(w.rnd, 18, D(2026, m, 1), 100 * m) if m < 7 else []
        w.sheet(f"{FULL[m - 1]}").table(2, 1, H6, rows)
        out += [x + [D(2026, m, 1)] for x in rows]
    w.want(H6 + ["Month"], out)


@case
def month_sheets_two_lists_each(w):
    a, b = [], []
    for m in (4, 5, 6):
        s = w.sheet(f"{m:02d}-2026")
        r1 = sales(w.rnd, 12, D(2026, m, 1), 100 * m)
        r2 = [[w.rnd.choice(MEN), w.rnd.randint(1, 26), w.rnd.randint(300, 900)] for _ in range(8)]
        s.table(1, 1, H6, r1)
        s.table(1, 9, ["WORKER", "DAYS", "WAGE"], r2)
        a += [x + [D(2026, m, 1)] for x in r1]
        b += [x + [D(2026, m, 1)] for x in r2]
    w.want(H6 + ["Month"], a)
    w.want(["WORKER", "DAYS", "WAGE", "Month"], b)


@case
def day_sheets_over_months(w):
    out, h = [], ["WORKER", "PCS", "WT"]
    for i in range(9):
        d = D(2026, 6, 27) + DAY * i
        rows = [[w.rnd.choice(MEN), w.rnd.randint(1, 90), w.rnd.randint(1, 90)] for _ in range(5)]
        w.sheet(f"{d.day} {MON[d.month - 1]}").table(1, 1, h, rows)
        out += [x + [d] for x in rows]
    w.books[0] = ("Work 2026.xlsx", *w.books[0][1:])
    w.want(h + ["Date"], out)


@case
def cross_multi_measure_status(w):
    """Two columns a day, the day only over the first, a remark at the end."""
    s, rnd, out = w.sheet("July-26"), w.rnd, []
    days = [d for d in month_days(2026, 7) if d.weekday() < 6]
    s.row(1, 1, ["MC NO", "SIZE"], bold=True)
    for i, d in enumerate(days):
        s.put(1, 3 + 2 * i, f"{d:%d/%m/%y}", bold=True)
        s.row(2, 3 + 2 * i, ["DAY", "NIGHT"], bold=True)
    s.put(1, 3 + 2 * len(days), "REMARK", bold=True)
    for j in range(9):
        note = rnd.choice([None, "belt changed"])
        s.row(3 + j, 1, [f"M{j + 1}", rnd.randint(10, 20)])
        e = [f"M{j + 1}", s.ws.cell(3 + j, 2).value, note]
        for i, d in enumerate(days):
            v = [rnd.randint(100, 900), rnd.randint(100, 900)]
            s.row(3 + j, 3 + 2 * i, v)
            out.append(e + [d] + v)
        s.put(3 + j, 3 + 2 * len(days), note)
    w.want(["MC NO", "SIZE", "REMARK", "Date", "DAY", "NIGHT"], out)


@case
def cross_date_and_measure_in_one_cell(w):
    s, rnd, out = w.sheet("Sheet1"), w.rnd, []
    days = [D(2026, 7, 1) + DAY * i for i in range(12)]
    h = ["ITEM"]
    for d in days:
        h += [f"{d:%d/%m/%Y} In", f"{d:%d/%m/%Y} Out"]
    s.row(1, 1, h, bold=True)
    for j, n in enumerate(ITEMS):
        v = [[rnd.randint(1, 9), rnd.randint(1, 9)] for _ in days]
        s.row(2 + j, 1, [n] + [x for y in v for x in y])
        out += [[n, d] + y for d, y in zip(days, v)]
    w.want(["ITEM", "Date", "In", "Out"], out)


@case
def cross_total_columns_inside(w):
    """A week's total after every seven days."""
    s, rnd, out = w.sheet("Aug 26"), w.rnd, []
    days = list(month_days(2026, 8))
    cols, c = [], 3
    s.row(3, 1, ["CODE", "NAME"], bold=True)
    for i, d in enumerate(days):
        s.put(3, c, d, bold=True)
        cols.append(c)
        c += 1
        if i % 7 == 6:
            s.put(3, c, "WEEK TOTAL", bold=True)
            c += 1
    s.put(3, c, "MONTH", bold=True)
    for j, m in enumerate(MEN):
        r = 4 + j
        s.row(r, 1, [101 + j, m])
        start = 3
        for i, d in enumerate(days):
            v = rnd.randint(1, 99)
            s.put(r, cols[i], v)
            out.append([101 + j, m, d, v])
            if i % 7 == 6:
                s.put(r, cols[i] + 1, F(f"=SUM({L(start)}{r}:{L(cols[i])}{r})", 5))
                start = cols[i] + 2
        s.put(r, c, F(f"=SUM(C{r}:{L(c - 1)}{r})/2", 5))
    w.want(["CODE", "NAME", "Date", "Value"], out)


@case
def cross_hidden_old_days(w):
    s = w.sheet("Status")
    days = [D(2026, 9, 1) + DAY * i for i in range(25)]
    s.row(1, 1, ["BAG", "PARTY"], bold=True)
    out = []
    for i, d in enumerate(days):
        s.put(1, 3 + i, d, bold=True)
        if i < 18:
            s.ws.column_dimensions[L(3 + i)].hidden = True
    for j in range(12):
        s.row(2 + j, 1, [900 + j, NAMES[j % 10]])
        for i, d in enumerate(days):
            v = w.rnd.choice(["CAST", "FILE", "SET"])
            s.put(2 + j, 3 + i, v)
            out.append([900 + j, NAMES[j % 10], d, v])
    w.want(["BAG", "PARTY", "Date", "Status"], out)


@case
def cross_sections(w):
    """Departments as label rows between the workers."""
    s, rnd, out = w.sheet("Jul 2026"), w.rnd, []
    days = list(month_days(2026, 7))
    s.row(1, 1, ["NAME"] + [d.day for d in days], bold=True)
    r = 2
    for dep, men in (("FILING", MEN[:4]), ("SETTING", MEN[4:8]), ("POLISH", MEN[8:])):
        s.put(r, 1, dep, bold=True)
        for m in men:
            r += 1
            v = [rnd.randint(1, 12) for _ in days]
            s.row(r, 1, [m] + v)
            out += [[m, d, x, dep] for d, x in zip(days, v)]
        r += 1
    w.want(["NAME", "Date", "Value", "Section"], out)


@case
def cross_two_blocks_same_sheet(w):
    """Production above, rejection below, each with its own days."""
    s, rnd = w.sheet("Jul 2026"), w.rnd
    days = list(month_days(2026, 7))
    r = 1
    for t in ("PRODUCTION", "REJECTION"):
        out = []
        s.put(r, 1, t, bold=True)
        s.row(r + 1, 1, ["MACHINE"] + [d.day for d in days] + ["TOTAL"], bold=True)
        for j in range(6):
            v = [rnd.randint(1, 99) for _ in days]
            s.row(r + 2 + j, 1, [f"M{j + 1}"] + v + [F(f"=SUM(B{r + 2 + j}:AF{r + 2 + j})", sum(v))])
            out += [[f"M{j + 1}", d, x, t] for d, x in zip(days, v)]
        r += 11
        w.wants.append({"fields": ["MACHINE", "Date", "Value"], "rows": [[js(y) for y in x[:3]] for x in out]})


@case
def cross_measures_down(w):
    """In, out and hours under each other, days across."""
    s, rnd, out = w.sheet("Jul 2026"), w.rnd, []
    days = list(month_days(2026, 7))
    s.row(1, 1, ["EMP", "NAME", "TYPE"] + [d.day for d in days], bold=True)
    for j, m in enumerate(MEN[:6]):
        for k, t in enumerate(("IN", "OUT", "OT")):
            r = 2 + 3 * j + k
            v = [rnd.randint(1, 12) for _ in days]
            s.row(r, 3, [t] + v)
            out += [[j + 1, m, t, d, x] for d, x in zip(days, v)]
        s.merge(2 + 3 * j, 1, 4 + 3 * j, 1, j + 1)
        s.merge(2 + 3 * j, 2, 4 + 3 * j, 2, m)
    w.want(["EMP", "NAME", "TYPE", "Date", "Value"], out)


@case
def one_column_per_category(w):
    s, rnd = w.sheet("Expense"), w.rnd
    h = ["DATE", "TEA", "DIESEL", "REPAIR", "WAGES", "TOTAL"]
    s.row(2, 1, h, bold=True)
    rows = []
    for i in range(20):
        v = [rnd.choice([None, rnd.randint(10, 900)]) for _ in range(4)]
        rows.append([D(2026, 7, 1) + DAY * i] + v + [F(f"=SUM(B{3 + i}:E{3 + i})", sum(x or 0 for x in v))])
        s.row(3 + i, 1, rows[-1])
    w.want(h, rows)


@case
def group_name_added_later(w):
    out = []
    for m in (4, 5):
        rows = sales(w.rnd, 9, D(2026, m, 1))
        s = w.sheet(f"{FULL[m - 1]} 2026")
        s.table(2, 1, H6, rows)
        if m == 4:
            s.merge(1, 3, 1, 6, "DESPATCH", bold=True, fill="DDDDDD")
        out += [x + [D(2026, m, 1)] for x in rows]
    w.want(["DATE", "CHALLAN NO", "DESPATCH / PARTY", "DESPATCH / ITEM", "DESPATCH / QTY", "DESPATCH / RATE", "Month"], out)


@case
def list_with_index_columns_only(w):
    s, rnd = w.sheet("Sheet1"), w.rnd
    rows = [[i + 1, rnd.choice(NAMES)] for i in range(12)]
    s.table(1, 1, ["SR NO", "PARTY"], rows)
    w.want(["SR NO", "PARTY"], rows)


@case
def pairs_of_lists_repeat(w):
    """The same three headings three times across, one list after the other."""
    s, rows = w.sheet("Sheet1"), [[i + 1, w.rnd.choice(NAMES), w.rnd.randint(1, 99)] for i in range(60)]
    for k in range(3):
        s.table(1, 1 + 4 * k, ["SR", "PARTY", "PCS"], rows[20 * k:20 * k + 20])
    w.want(["SR", "PARTY", "PCS"], rows)


# ---------------------------------------------------------------- mixtures
WORDS = "LOT NO,BAG NO,DESIGN,COLOUR,GROSS WT,NET WT,PCS,HOURS,REASON,GRADE,SHIFT,OPERATOR,MACHINE,TABLE,LENGTH,WIDTH,AMOUNT,DISCOUNT,TAX,FREIGHT,TRUCK NO,DRIVER,PLACE".split(",")
KINDS = {"LOT NO": "code", "BAG NO": "int", "DESIGN": "code", "COLOUR": "word", "GROSS WT": "num", "NET WT": "num", "PCS": "int", "HOURS": "int", "REASON": "note", "GRADE": "word", "SHIFT": "word", "OPERATOR": "name", "MACHINE": "code",
         "TABLE": "int", "LENGTH": "num", "WIDTH": "num", "AMOUNT": "num", "DISCOUNT": "blankish", "TAX": "num", "FREIGHT": "blankish", "TRUCK NO": "code", "DRIVER": "name", "PLACE": "word"}


def value(rnd, k):
    return {"code": lambda: f"{rnd.choice('ABCD')}{rnd.randint(100, 9999)}", "int": lambda: rnd.randint(1, 5000), "num": lambda: round(rnd.uniform(1, 500), 3), "word": lambda: rnd.choice(["Red", "Blue", "Green", "White"]),
            "name": lambda: rnd.choice(MEN), "note": lambda: rnd.choice([None] * 5 + ["late", "torn", "ok by phone"]), "blankish": lambda: rnd.choice([None, None, rnd.randint(1, 90)])}[k]()


def mixture(seed):
    def f(w):
        rnd = w.rnd = random.Random(seed)
        heads = ["DATE"] * (rnd.random() < .85) + ["DOC NO", "PARTY"] + rnd.sample(WORDS, rnd.randint(2, 9))
        nums = [h for h in heads if KINDS.get(h) in ("int", "num")]
        if not nums:
            heads.append("PCS")
            nums = ["PCS"]
        months = rnd.random() < .4
        style = rnd.choice([dict(bold=True, fill="DDEBF7"), dict(bold=True, fill=None), dict(bold=True, fill=None), dict(bold=False, fill=None)])
        top, left = rnd.choice([1, 1, 2, 3, 4, 6]), rnd.choice([1, 1, 1, 2, 3])
        text_dates, blanks, subs, foot, side = (rnd.random() < p for p in (.2, .25, .3, .5, .3))
        group = rnd.random() < .3 and len(heads) >= 6
        serial = rnd.random() < .3
        if serial:
            heads = ["SR NO"] + heads
        name = lambda i, h: h
        out, no, cut = [], 0, rnd.randint(1, 2)
        for m in (rnd.sample(range(4, 13), 3) if months else [7]):
            s = w.sheet(rnd.choice([f"{MON[m - 1]} 2026", f"{FULL[m - 1]} 26", f"{m:02d}-2026"]) if months else rnd.choice(["Sheet1", "Register", "DATA"]))
            r = top
            for i in range(top - 1):
                if rnd.random() < .6:
                    v = rnd.choice(["VIJAY MILLS PVT LTD", "Daily register", "Unit II", "For internal use only"])
                    if rnd.random() < .5:
                        s.merge(1 + i, left, 1 + i, left + len(heads) - 1, v, bold=True)
                    else:
                        s.put(1 + i, left, v, bold=rnd.random() < .5)
            if group:
                a, b = 3, len(heads) - cut
                mid = (a + b) // 2
                ga = {}
                for x, y, t in ((a, mid, "PART ONE"), (mid, b, "PART TWO")):
                    if y - x >= 2:
                        s.merge(r, left + x, r, left + y - 1, t, bold=True, fill=style["fill"])
                        ga.update({i: t for i in range(x, y)})
                for i, h in enumerate(heads):
                    if i not in ga:
                        s.merge(r, left + i, r + 1, left + i, h, bold=True, fill=style["fill"])
                    else:
                        s.put(r + 1, left + i, h, bold=True, fill=style["fill"])
                full = [f"{ga[i]} / {h}" if i in ga else h for i, h in enumerate(heads)]
                r += 2
            else:
                s.row(r, left, heads, **style)
                full = heads
                r += 1
            n = rnd.randint(8, 40)
            since = r
            sums = {h: 0 for h in nums}
            sr = 0
            for i in range(n):
                no += 1
                sr += 1
                d = D(2026, m, 1 + min(27, i * 27 // n))
                x = [{"DATE": d, "DOC NO": f"D-{1000 + no}", "PARTY": rnd.choice(NAMES), "SR NO": sr}.get(h) or value(rnd, KINDS.get(h, "note")) for h in heads]
                s.row(r, left, [f"{v:%d-%m-%Y}" if text_dates and isinstance(v, D) else v for v in x])
                out.append(x + ([D(2026, m, 1)] if months else []))
                for h in nums:
                    sums[h] += x[heads.index(h)]
                r += 1
                if subs and rnd.random() < .15 and i < n - 1 and r - since > 1:
                    t = [None] * len(heads)
                    t[heads.index("PARTY")] = rnd.choice(["Total", "SUB TOTAL", "Sub Total :"])
                    for h in nums:
                        c = L(left + heads.index(h))
                        t[heads.index(h)] = F(f"=SUM({c}{since}:{c}{r - 1})", round(sums[h], 3))
                        sums[h] = 0
                    s.row(r, left, t, bold=rnd.random() < .7)
                    r += 1
                    since = r
                if blanks and rnd.random() < .1:
                    r += 1
            if foot:
                t = [None] * len(heads)
                t[rnd.choice([0, heads.index("PARTY")])] = rnd.choice(["TOTAL", "Grand Total", "G. TOTAL"])
                for h in nums:
                    c = L(left + heads.index(h))
                    t[heads.index(h)] = F(f"=SUM({c}{top + 1}:{c}{r - 1})", 12345)
                s.row(r + rnd.randint(0, 1), left, t, bold=True)
                if rnd.random() < .5:
                    s.put(r + 4, left, rnd.choice(["Checked by", "Note: weights as per old scale", "E & OE"]))
            if side:
                for _ in range(rnd.randint(1, 3)):
                    s.put(rnd.randint(top + 2, r), left + len(heads) + rnd.randint(1, 3), rnd.choice(["ask Ramesh", "old rate", 4500, "?"]))
        w.want(full + (["Month"] if months else []), out)

    f.__name__ = f"mix{seed}"
    return f


if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    first = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    for i, f in enumerate(CASES + [mixture(first + k) for k in range(n)]):
        w = W(f.__name__, random.Random(5000 + i))
        f(w)
        w.save(out)
    print(len(CASES), "cases and", n, "mixtures")
