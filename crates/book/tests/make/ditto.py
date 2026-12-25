"""Marks for "the same as above", in some months and some columns: python3 ditto.py <out folder> [random books] [first seed]."""
import os
import random
import sys

import make
from make import *

make.CASES = CASES = []
HEADS = ["DATE", "SLIP NO", "PARTY", "ITEM", "SITE", "QTY", "RATE"]
MARKS = ['"', "''", "do", "-do-", "ditto", "same", ",,", '- " -', "Do.", "-DO-", "”", "wahi", "Same as above", "idem"]


def month(w, title, m, marks, cols, *, blocks=False, share=1.0, days=12, n=(1, 6), start=1):
    """One sheet; `marks` stand in the columns `cols` where the value is the one above."""
    rnd = w.rnd
    s, out, r = w.sheet(title), [], 1
    s.put(1, 1, f"GATE REGISTER {FULL[m - 1].upper()} 2026", bold=True)
    r = 2
    if not blocks:
        s.row(r, 1, HEADS, bold=True, fill="DDDDDD")
        r += 1
    no = 100 * m
    before = None
    for d in sorted(rnd.sample(range(1, 28), days)):
        day = D(2026, m, d)
        k = rnd.randint(*n)
        if blocks:
            s.put(r, 1, f"DATE : {day:%d/%m/%Y}", bold=True)
            s.row(r + 1, 1, HEADS[1:], bold=True, fill="DDDDDD")
            r += 2
            before = None
        party, item, site = rnd.choice(NAMES), rnd.choice(ITEMS), rnd.choice(["Yard", "Main gate", "Unit 2 store"])
        for i in range(k):
            if rnd.random() < 0.3:
                party = rnd.choice(NAMES)
            if rnd.random() < 0.4:
                item = rnd.choice(ITEMS)
            if rnd.random() < 0.2:
                site = rnd.choice(["Yard", "Main gate", "Unit 2 store"])
            qty = before[5] if before and rnd.random() < 0.3 else rnd.randint(1, 60)
            x = [day, f"S{no}", party, item, site, qty, rnd.choice([12.5, 14, 18])]
            no += 1
            shown = list(x)
            if before and marks:
                for c in cols:
                    if x[c] == before[c] and rnd.random() < share:
                        shown[c] = marks if isinstance(marks, str) else rnd.choice(marks)
            s.row(r, 1, shown[1:] if blocks else shown)
            out.append((x[1:] + [day] if blocks else x) + [D(2026, m, 1)])
            before = x
            r += 1
        if blocks:
            r += 1
    return out


def book(w, plan, **k):
    """`plan`: (month, marks, columns) for every sheet."""
    out = []
    for m, marks, cols in plan:
        out += month(w, f"{MON[m - 1].upper()} 26", m, marks, cols, **k)
    w.want((HEADS[1:] + ["Date"] if k.get("blocks") else HEADS) + ["Month"], out)


def named(called, plan, **k):
    f = lambda w: book(w, plan, **k)
    f.__name__ = called
    CASES.append(f)


for i, mark in enumerate(MARKS):
    named(f"mark_{i}_everywhere", [(m, mark, (0, 2, 3, 4)) for m in (4, 5, 6)])
named("marks_in_one_month", [(4, None, ()), (5, "-do-", (0, 2)), (6, None, ())])
named("marks_in_the_newest_month", [(4, None, ()), (5, None, ()), (6, '"', (0, 2, 3))])
named("another_mark_every_month", [(4, "do", (0,)), (5, '"', (0, 2, 4)), (6, "ditto", (2, 3))])
named("two_marks_on_a_sheet", [(4, ('"', "do"), (0, 2, 3)), (5, ('"', "do"), (0, 2, 3))])
named("marks_for_numbers", [(4, '"', (5, 6)), (5, "do", (0, 5, 6))])
named("marks_in_day_blocks", [(4, "-do-", (2, 3)), (5, '"', (2, 3, 4)), (6, "do", (2,))], blocks=True, n=(3, 7), days=6)
named("half_of_them_in_full", [(4, "do", (0, 2, 3)), (5, "do", (0, 2, 3))], share=0.5)
named("a_word_of_the_office", [(4, "usi", (0, 2, 3, 4)), (5, "usi", (0, 2, 3, 4))], n=(2, 6))


@CASES.append
def inch_sign_is_a_unit(w):
    """The sign stands on the first line too, so it is a value."""
    s, rnd = w.sheet("Sizes"), w.rnd
    h = ["CODE", "SIZE", "UNIT", "QTY"]
    rows = [[f"P{100 + i}", rnd.randint(1, 9), ['"', "mm", '"', "cm"][i % 4], rnd.randint(1, 50)] for i in range(24)]
    s.table(1, 1, h, rows)
    w.want(h, rows)


@CASES.append
def same_is_an_answer(w):
    s, rnd = w.sheet("Checks"), w.rnd
    h = ["JOB", "COLOUR", "RESULT", "QTY"]
    rows = [[f"J{100 + i}", rnd.choice(["Red", "Blue", "Green"]), ["lighter", "same", "darker"][i % 3], rnd.randint(1, 50)] for i in range(24)]
    s.table(1, 1, h, rows)
    w.want(h, rows)


@CASES.append
def two_letter_days(w):
    s, rnd = w.sheet("Rota"), w.rnd
    h = ["MAN", "OFF ON", "HOURS"]
    rows = [[f"{rnd.choice(MEN)} {i}", ["LU", "MA", "DO", "MI", "JU", "DO"][i % 6], rnd.randint(4, 9)] for i in range(24)]
    s.table(1, 1, h, rows)
    w.want(h, rows)


@CASES.append
def pending_is_no_mark(w):
    s, rnd = w.sheet("Orders"), w.rnd
    h = ["ORDER", "PARTY", "SENT ON", "QTY", "REMARK"]
    rows = []
    for i in range(30):
        late = i % 3 == 1
        rows.append([f"O{100 + i}", rnd.choice(NAMES), "waiting" if late else D(2026, 7, 1 + i // 2 + i % 3 // 2), rnd.randint(1, 50), "call them" if late else None])
    s.table(1, 1, h, rows)
    w.want(h, rows)


def ditto_mix(seed):
    def f(w):
        rnd = w.rnd
        blocks = rnd.random() < 0.3
        a = rnd.randint(1, 9)
        cols = [2, 3, 4, 5, 6] + ([] if blocks else [0, 0])
        plan = []
        for m in range(a, a + rnd.randint(1, 4)):
            some = tuple(set(rnd.sample(cols, rnd.randint(1, 4))))
            plan.append((m, rnd.choice([None, rnd.choice(MARKS), rnd.choice(MARKS), rnd.choice(MARKS)]), some))
        book(w, plan, blocks=blocks, share=rnd.choice([1.0, 1.0, 0.7]), days=rnd.randint(5, 14), n=(1, rnd.randint(3, 8)))

    f.__name__ = f"ditto{seed}"
    return f


if __name__ == "__main__":
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    first = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    CASES += [ditto_mix(s) for s in range(first, first + n)]
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    for i, f in enumerate(CASES):
        w = W(f.__name__, random.Random(8000 + i))
        f(w)
        w.save(out)
    print(len(CASES), "cases")
