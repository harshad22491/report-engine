"""Month sheets as offices dress them: titles, merged totals, counts, rules, print areas, hidden rows, a list beside.

python3 months.py <out folder> [number of random books] [first seed]
"""
import os
import random
import sys

from openpyxl.formatting.rule import CellIsRule, FormulaRule
from openpyxl.styles import Alignment
from openpyxl.worksheet.datavalidation import DataValidation
from openpyxl.workbook.defined_name import DefinedName
from openpyxl.worksheet.pagebreak import Break

import make
from make import *

make.CASES = CASES = []
HEADS = ["DATE", "BILL NO", "PARTY", "MODE", "QTY", "RATE", "AMOUNT"]
MODES = ["CASH", "BANK", "CARD"]


def last(m):
    return (D(2026 + m // 12, m % 12 + 1, 1) - DAY).day


def said(how, m):
    """The month in a text."""
    return {"long": f"{FULL[m - 1]} 2026", "caps": f"{FULL[m - 1].upper()}", "short": f"{MON[m - 1]}-26", "span": f"01/{m:02}/2026 to {last(m)}/{m:02}/2026"}[how]


def records(rnd, m, n, no, falls):
    """n bills of a month; `falls`: the days, or None for days that rise over the month."""
    out = []
    for i in range(n):
        d = falls or D(2026, m, 1 + i * (last(m) - 1) // max(1, n))
        q, p = rnd.randint(1, 40), rnd.randint(5, 90)
        out.append([d, f"B/{no + i}", rnd.choice(NAMES), rnd.choice(MODES), q, p, q * p])
    return out


def write_rows(s, r, rows, o):
    for i, x in enumerate(rows):
        q = r + i
        x = list(x)
        x[6] = F(f"=E{q}*F{q}", x[6]) if o["formula"] else x[6]
        s.row(q, 1, x)
        if o["pair"]:
            # the name stands over two cells on every row
            s.ws.merge_cells(start_row=q, start_column=8, end_row=q, end_column=9)
            s.put(q, 8, "ok" if i % 3 else "see note")
        if o["height"]:
            s.ws.row_dimensions[q].height = 21


def total_block(s, r, a, b, rows, o, m, day=None):
    """The rows under the records a..b, from row r on. Returns the next free row."""
    rnd = s.w.rnd
    word = f"TOTAL FOR {day:%d/%m/%Y}" if day else f"TOTAL FOR {said(o['says'], m)}" if o["period"] else "TOTAL"
    st = dict(bold=o["bold"])
    if o["merged"]:
        s.merge(r, 1, r, 4, word, fill="FFF2CC", **st)
        s.ws.cell(r, 1).alignment = Alignment(horizontal="right")
    else:
        s.put(r, 1, word, **st)
    for j, c in ((4, "E"), (6, "G")):
        v = sum(x[j] for x in rows)
        s.put(r, j + 1, v if o["typed"] else F(f"=SUM({c}{a}:{c}{b})", v), **st)
    if o["height"]:
        s.ws.row_dimensions[r].height = 30
    r += 1
    if o["count"]:
        t = o["count"].format(n=len(rows))
        if o["merged"]:
            s.merge(r, 1, r, 7, t)
        else:
            s.put(r, 3, t)
        r += 1
    if o["split"]:
        for k in MODES:
            if o["merged"]:
                s.merge(r, 1, r, 6, k)
            else:
                s.put(r, 6, k)
            s.put(r, 7, F(f'=SUMIF(D{a}:D{b},"{k}",G{a}:G{b})', sum(x[6] for x in rows if x[3] == k)))
            r += 1
    return r


def book(w, o):
    rnd, out, side_out = w.rnd, [], []
    no = 100
    heads = HEADS + (["REMARK"] if o["pair"] else [])
    grey = dict(bold=True, fill="DDDDDD")
    for k, m in enumerate(o["months"]):
        s = w.sheet({"full": f"{FULL[m - 1]}", "year": f"{MON[m - 1]} 2026", "caps": f"{MON[m - 1].upper()}-26"}[o["names"]])
        ws = s.ws
        r = 1
        if o["title"]:
            t = f"SALES REGISTER FOR {said(o['says'], m)}"
            if o["merged"]:
                s.merge(1, 1, 1, 7, t, bold=True)
            else:
                s.put(1, 1, t, bold=True)
            r = 2
        if o["number"]:
            s.put(r, 1, f"Sheet No. {k + 4}")
            r += 1
        r += o["title"] and o["gap"]
        first = None
        if o["daily"]:
            days = [D(2026, m, 1) + DAY * i for i in range(rnd.randint(3, 5))]
            for d in days:
                n = rnd.randint(2, 7)
                rows = records(rnd, m, n, no, d)
                no += n
                if o["merged"]:
                    s.merge(r, 1, r, 7, f"BILLS OF {d:%d/%m/%Y}", bold=True)
                else:
                    s.put(r, 1, f"BILLS OF {d:%d/%m/%Y}", bold=True)
                s.row(r + 1, 1, heads, **grey)
                write_rows(s, r + 2, rows, o)
                a, b = r + 2, r + 1 + n
                first = first or a
                r = total_block(s, b + 1, a, b, rows, o, m, d if o["period"] else None) + 1
                out += [x + (["ok" if i % 3 else "see note"] if o["pair"] else []) + [d, D(2026, m, 1)] for i, x in enumerate(rows)]
            end = r - 2
        else:
            n = rnd.randint(*o["size"])
            rows = records(rnd, m, n, no, None)
            no += n
            s.row(r, 1, heads, **grey)
            head = r
            a, b = r + 1, r + n
            first = a
            write_rows(s, a, rows, o)
            for q in o["hide"]:
                if a + q <= b:
                    ws.row_dimensions[a + q].hidden = True
            r = b + 1 + o["space"]
            if o["total"]:
                r = total_block(s, r, a, b, rows, o, m)
            end = r - 1
            out += [x + (["ok" if i % 3 else "see note"] if o["pair"] else []) + [D(2026, m, 1)] for i, x in enumerate(rows)]
            if o["rules"]:
                ws.conditional_formatting.add(f"G{a}:G{b}", CellIsRule(operator="greaterThan", formula=["3000"], font=Font(color="FF0000")))
                ws.conditional_formatting.add(f"A{a}:G{b}", FormulaRule(formula=[f'$D{a}="BANK"'], fill=PatternFill("solid", bgColor="CCFFCC")))
                v = DataValidation(type="list", formula1='"CASH,BANK,CARD"', allow_blank=True)
                v.add(f"D{a}:D{b}")
                ws.add_data_validation(v)
            if o["filter"]:
                ws.auto_filter.ref = f"A{head}:G{b}"
            if o["name"]:
                w.wb.defined_names[f"Bills{MON[m - 1]}"] = DefinedName(f"Bills{MON[m - 1]}", attr_text=f"'{ws.title}'!$G${a}:$G${b}")
                ws.defined_names["Amounts"] = DefinedName("Amounts", attr_text=f"'{ws.title}'!$G${a}:$G${b}")
            if o["breaks"] and n > 12:
                ws.row_breaks.append(Break(id=a + 10))
            if o["side"]:
                # a short list of its own beside the long one
                q = rnd.randint(4, 9)
                x = [[D(2026, m, 1 + 2 * i), rnd.choice(["Tea", "Diesel", "Stamps", "Porter"]), rnd.randint(20, 900)] for i in range(q)]
                s.row(head, 11, ["SPENT ON", "WHAT", "RUPEES"], **grey)
                for i, y in enumerate(x):
                    s.row(a + i, 11, y)
                s.row(a + q, 11, ["Total", None, F(f"=SUM(M{a}:M{a + q - 1})", sum(y[2] for y in x))], bold=True)
                side_out += [y + [D(2026, m, 1)] for y in x]
        if o["foot"]:
            t = {"sign": "Checked by", "says": f"Certified for {said('long', m)}"}[o["foot"]]
            s.merge(end + 3, 5, end + 3, 7, t)
            end += 3
        if o["print"]:
            ws.print_area = f"A1:I{end}"
            ws.print_title_rows = "1:2"
    w.want(heads + (["Sheet date"] if o["daily"] else []) + ["Month"], out)
    if side_out:
        w.want(["SPENT ON", "WHAT", "RUPEES", "Month"], side_out)


PLAIN = dict(
    months=(4, 5, 6), names="year", title=True, says="long", gap=1, number=False, daily=False, merged=True, period=True, typed=False, count=None, split=False, bold=True,
    formula=True, pair=False, height=False, hide=(), space=0, total=True, rules=False, filter=False, name=False, breaks=False, side=False, foot=None, print=False, size=(8, 30),
)


def named(called, **k):
    f = lambda w: book(w, {**PLAIN, **k})
    f.__name__ = called
    CASES.append(f)


named("merged_total_of_the_month")
named("total_says_the_month_in_capitals", says="caps")
named("total_says_from_and_to", says="span")
named("count_under_the_total", count="{n} bills")
named("count_in_words_before", count="No. of bills : {n}")
named("total_block_of_many_rows", count="{n} bills", split=True)
named("typed_totals", typed=True, count="{n} bills")
named("total_after_a_free_row", space=1, split=True)
named("no_merges_total_block", merged=False, split=True, count="{n} bills")
named("rules_and_print_area", rules=True, print=True, filter=True, name=True, breaks=True, foot="sign")
named("heights_and_hidden_rows", height=True, hide=(0, 2, 5))
named("pair_of_cells_on_every_row", pair=True, height=True)
named("list_beside", side=True, count="{n} bills")
named("list_beside_no_merges", side=True, merged=False, title=False)
named("numbered_sheets", number=True, foot="says")
named("days_with_merged_titles", daily=True)
named("days_with_counts", daily=True, count="{n} bills", split=True)
named("days_with_counts_no_merges", daily=True, count="{n} bills", merged=False, height=True)
named("days_typed_totals", daily=True, typed=True, foot="says")
named("days_print_area", daily=True, print=True, foot="sign", period=False)
named("two_months_only", months=(7, 8), count="{n} bills", foot="says")
named("one_month_only", months=(7,), count="{n} bills", foot="says", split=True, rules=True, print=True)
named("over_the_year_end", months=(10, 11, 12), names="caps", says="span")


def days_named(w, months=(1, 2, 3), measures=("TRIPS", "KM"), comma=False):
    """Days across; the totals name the days one by one."""
    rnd, out = w.rnd, []
    k = len(measures)
    for m in months:
        s = w.sheet(f"{MON[m - 1].upper()} 26")
        n = last(m)
        s.put(1, 1, f"TRIP SHEET {FULL[m - 1].upper()} 2026", bold=True)
        s.row(2, 1, ["VEHICLE", "DRIVER"], bold=True)
        s.row(3, 1, [None, None] + list(measures) * n + [f"TOTAL {x}" for x in measures], bold=True)
        for d in range(n):
            s.merge(2, 3 + d * k, 2, 2 + (d + 1) * k, D(2026, m, d + 1), bold=True)
        for i, v in enumerate(["GJ05A1", "GJ05B2", "GJ05C3", "GJ05D4"]):
            r = 4 + i
            s.row(r, 1, [v, MEN[i]])
            sums = [0] * k
            for d in range(n):
                got = [rnd.randint(1, 9) if rnd.random() < 0.8 else None for _ in measures]
                s.row(r, 3 + d * k, got)
                sums = [a + (b or 0) for a, b in zip(sums, got)]
                if any(got):
                    out.append([v, MEN[i], D(2026, m, d + 1)] + got)
            for j in range(k):
                cells = [f"{L(3 + d * k + j)}{r}" for d in range(n)]
                s.put(r, 3 + n * k + j, F("=SUM(" + ",".join(cells) + ")" if comma else "=" + "+".join(cells), sums[j]))
        s.put(9, 1, "TOTAL", bold=True)
        for c in range(3, 3 + n * k + k):
            s.put(9, c, F(f"=SUM({L(c)}4:{L(c)}8)", 0), bold=True)
    w.want(["VEHICLE", "DRIVER", "Date"] + list(measures), out)


CASES.append(days_named)
f = lambda w: days_named(w, (2, 3), ("TRIPS", "KM", "LITRES"), True)
f.__name__ = "days_named_with_commas"
CASES.append(f)


@case
def day_on_its_first_row_only(w):
    """The day is written once, on the first record of the day."""
    rnd, out = w.rnd, []
    for m in (5, 6, 7):
        s = w.sheet(f"{MON[m - 1]} 26")
        s.put(1, 1, f"ISSUES {FULL[m - 1].upper()} 2026", bold=True)
        s.row(2, 1, ["DATE", "SLIP", "ITEM", "QTY", "SITE"], bold=True)
        r = 3
        for d in range(1, 26, 2):
            for i in range(rnd.randint(1, 5)):
                x = [D(2026, m, d), 1000 * m + r, rnd.choice(ITEMS), rnd.randint(1, 20), rnd.choice(NAMES)]
                s.row(r, 1, x if i == 0 else [None] + x[1:])
                out.append(x + [D(2026, m, 1)])
                r += 1
    w.want(["DATE", "SLIP", "ITEM", "QTY", "SITE", "Month"], out)


def month_mix(seed):
    def f(w):
        rnd = w.rnd
        yes = lambda p: rnd.random() < p
        a = rnd.randint(3, 9)
        daily = yes(0.3)
        book(w, dict(
            months=tuple(range(a, a + rnd.randint(2, 4))), names=rnd.choice(["full", "year", "caps"]), title=yes(0.7), says=rnd.choice(["long", "caps", "short", "span"]), gap=rnd.randint(0, 1),
            number=yes(0.2), daily=daily, merged=yes(0.7), period=yes(0.6), typed=yes(0.2), count=rnd.choice([None, None, "{n} bills", "Bills: {n}", "TOTAL {n} NOS"]), split=yes(0.4), bold=yes(0.8),
            formula=yes(0.7), pair=yes(0.2), height=yes(0.3), hide=tuple(rnd.sample(range(8), rnd.randint(1, 4))) if yes(0.2) else (), space=rnd.choice([0, 0, 0, 1]), total=yes(0.85),
            rules=yes(0.4), filter=yes(0.3), name=yes(0.3), breaks=yes(0.2), side=yes(0.3) and not daily, foot=rnd.choice([None, None, "sign", "says"]), print=yes(0.4), size=rnd.choice([(4, 9), (15, 60)]),
        ))

    f.__name__ = f"months{seed}"
    return f


if __name__ == "__main__":
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    first = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    CASES += [month_mix(s) for s in range(first, first + n)]
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    for i, f in enumerate(CASES):
        w = W(f.__name__, random.Random(7000 + i))
        f(w)
        w.save(out)
    print(len(CASES), "cases")
