"""One report whose months are laid out differently: python3 across.py <out folder> [random books] [first seed].

Days across, names across, plain lists, a sheet for each house; free columns between the blocks, days in the
heading text, names over the blocks, blocks that stand alone, headings renamed for one month.
"""
import os
import random
import sys

import make
from make import *

make.CASES = CASES = []
WHO = ["Unit A", "Unit B", "Unit C", "Unit D", "Unit E", "Unit F"]
PEOPLE = ["Ravi", "Suresh", "Meena", "Anil", "Kavita", "Imran"]


def truth(rnd, m, who, measures, days=None, share=0.85):
    """{(day, name): [values]}, some days without work."""
    out = {}
    all_days = list(month_days(2026, m))
    for d in all_days[: days or 99]:
        for i, w in enumerate(who):
            if rnd.random() < share or d.day <= 2:
                out[d, w] = [rnd.randint(1, 9 * 10**j) for j in range(measures)]
    return out


def total(s, r, a, b, c, v, name=None):
    s.put(r, c, F(f"=SUM({L(c)}{a}:{L(c)}{b})", v), bold=True)


def days_across(s, data, who, head, ms, o):
    """Names down, days across."""
    top, gap, how = o.get("top", 3), o.get("gap", 0), o.get("day", "date")
    days = sorted({d for d, _ in data}) if o.get("only") else sorted({x for d, _ in data for x in month_days(2026, d.month)})
    show = {"date": lambda d: d, "dm": lambda d: f"{d:%d/%m}", "num": lambda d: d.day, "text": lambda d: f"{d.day}-{d:%b}", "dmy": lambda d: f"{d:%d/%m/%y}"}[how]
    cap = o.get("extra")
    n = 2 if cap else 1
    w = len(ms)
    one = o.get("one")  # `01/04 LOADS` in one cell
    rows = 1 if one else 2
    s.put(1, 1, o.get("title", "DAILY SHEET"), bold=True)
    if o.get("weekday") and not one:
        rows = 3
    last = top + rows - 1
    for i, h in enumerate([head] + ([cap] if cap else [])):
        s.put(top, 1 + i, h, bold=True)
        if rows > 1 and o.get("merged", True):
            s.merge(top, 1 + i, last, 1 + i)
    col = {}
    c = n + 1
    for d in days:
        col[d] = c
        for j, h in enumerate(ms):
            if one:
                s.put(top, c + j, f"{show(d)} {h}", bold=True)
            else:
                s.put(last, c + j, h, bold=True)
        if not one:
            s.put(top, c, show(d), bold=True)
            if o.get("merged", True) and w > 1:
                s.merge(top, c, top, c + w - 1)
            if rows == 3:
                s.put(top + 1, c, f"{d:%a}", bold=True)
                if w > 1:
                    s.merge(top + 1, c, top + 1, c + w - 1)
        c += w + gap
    r = last + 1
    for i, x in enumerate(who):
        s.put(r + i, 1, x)
        if cap:
            s.put(r + i, 2, 50 + 10 * i)
        for d in days:
            for j, v in enumerate(data.get((d, x), [])):
                s.put(r + i, col[d] + j, v)
    if o.get("sums", True):
        s.put(r + len(who), 1, "TOTAL", bold=True)
        for d in days:
            for j in range(w):
                total(s, r + len(who), r, r + len(who) - 1, col[d] + j, sum(data[d, x][j] for x in who if (d, x) in data))
    if o.get("month_total"):
        s.put(top, c, f"{ms[-1]} MONTH", bold=True)
        for i, x in enumerate(who):
            s.put(r + i, c, F("=" + "+".join(f"{L(col[d] + w - 1)}{r + i}" for d in days), sum(data[d, x][-1] for d in days if (d, x) in data)))


def names_across(s, data, who, head, ms, o):
    """Days down, names across; `alone`: how many names stand below or beside the others in blocks of their own."""
    top, gap, w = o.get("top", 3), o.get("gap", 0), len(ms)
    alone = o.get("alone", 0)
    main, rest = who[: len(who) - alone], who[len(who) - alone:]
    days = sorted({d for d, _ in data})
    s.put(1, 1, o.get("title", "DAY SHEET"), bold=True)

    def block(top, left, names):
        s.put(top, left, head, bold=True)
        if o.get("merged", True):
            s.merge(top, left, top + 1, left)
        for i, x in enumerate(names):
            c = left + 1 + i * (w + gap)
            s.put(top, c, x, bold=True)
            if o.get("merged", True):
                s.merge(top, c, top, c + w - 1)
            s.row(top + 1, c, ms, bold=True)
        r = a = top + 2
        for k, d in enumerate(days):
            s.put(r, left, d)
            for i, x in enumerate(names):
                for j, v in enumerate(data.get((d, x), [])):
                    s.put(r, left + 1 + i * (w + gap) + j, v)
            r += 1
            if o.get("weeks") and (d.weekday() == 6 or k + 1 == len(days)):
                s.put(r, left, "week", bold=True)
                for i in range(len(names)):
                    for j in range(w):
                        c = left + 1 + i * (w + gap) + j
                        total(s, r, a, r - 1, c, sum(data[e, names[i]][j] for e in days[: k + 1][a - r:] if (e, names[i]) in data))
                r += 1
                a = r
        return r

    end = block(top, 1, main)
    if o.get("alone_beside"):
        c = 1 + len(main) * (w + gap) + 1 + (0 if gap else 1)
        for x in rest:
            block(top, c + 1, [x])
            c += w + 3
    else:
        for x in rest:
            end = block(end + 2, 1, [x])


def plain_list(s, data, who, heads, ms, o):
    s.put(1, 1, o.get("title", "DAY BOOK"), bold=True)
    s.row(3, 1, [heads[0], heads[1]] + ms, bold=True, fill="DDDDDD")
    r = 4
    for (d, x), v in sorted(data.items()):
        s.row(r, 1, [f"{d.month}/{d.day}/{d:%y}" if o.get("us") else d, x] + v)
        r += 1
    s.put(r, 1, "TOTAL", bold=True)
    for j in range(len(ms)):
        total(s, r, 4, r - 1, 3 + j, sum(v[j] for v in data.values()))


def report(w, months, ms, who=WHO, heads=("DATE", "MACHINE"), days=None, titles=None, newest=None, also=None):
    """`months`: (month, layout, options). `newest`: what the last heading words are when a month renames them."""
    out, seen_who, seen_day, period = [], None, None, False
    cap = next((o.get("extra") for _, _, o in months if o.get("extra")), None)
    for k, (m, how, o) in enumerate(months):
        names = o.get("who", who)
        data = truth(w.rnd, m, names, len(ms), days)
        s = w.sheet((titles or (lambda m: MON[m - 1].upper()))(m))
        words = o.get("ms", ms)
        if how == "days":
            days_across(s, data, names, heads[1], words, o)
            seen_who = heads[1]
        elif how == "names":
            names_across(s, data, names, heads[0], words, o)
            seen_day = heads[0]
        else:
            plain_list(s, data, names, heads, words, o)
            seen_who, seen_day = heads[1], heads[0]
        for (d, x), v in data.items():
            row = {"day": d, "who": x, "month": D(2026, m, 1), "cap": 50 + 10 * names.index(x) if how == "days" and o.get("extra") else None}
            out.append((row, v))
    period = not any(h == "days" for _, h, _ in months)
    fields = [("day", seen_day or "Date"), ("who", seen_who or "Group")] + ([("cap", cap)] if cap else [])
    end = [("month", "Month")] if period else []
    w.want([f[1] for f in fields] + (newest or ms) + [e[1] for e in end], [[r[f[0]] for f in fields] + v + [r[e[0]] for e in end] for r, v in out])
    if also:
        w.wants[-1]["also"] = also


def named(called, *a, **k):
    f = lambda w: report(w, *a, **k)
    f.__name__ = called
    CASES.append(f)


T3, T4 = ["LOADS", "KG", "REJECT"], ["TRIPS", "HOURS", "KM", "FUEL"]
named("days_with_free_columns", [(m, "days", {"gap": 1}) for m in (4, 5, 6)], T3)
named("days_with_free_columns_text", [(m, "days", {"gap": 1, "day": "dm"}) for m in (4, 5)], T4)
named("days_with_free_columns_unmerged", [(m, "days", {"gap": 1, "merged": False}) for m in (4, 5)], T4)
named("days_and_weekdays_over_them", [(m, "days", {"weekday": True, "gap": m % 2}) for m in (4, 5)], T3)
named("day_and_measure_in_one_cell", [(m, "days", {"one": True, "day": "dm"}) for m in (4, 5)], T3)
named("day_and_measure_in_one_cell_gaps", [(m, "days", {"one": True, "day": "text", "gap": 1}) for m in (4, 5)], T3)
named("days_with_a_fixed_column", [(m, "days", {"gap": 1, "extra": "CAP", "month_total": True}) for m in (4, 5)], T3)
named("days_joined_one_month", [(4, "days", {}), (5, "days", {"gap": 1}), (6, "days", {"weekday": True})], T3)
named("names_with_free_columns", [(m, "names", {"gap": 1}) for m in (4, 5)], T4, who=PEOPLE)
named("names_with_week_totals", [(4, "names", {"weeks": True}), (5, "names", {"weeks": True, "gap": 1})], T4, who=PEOPLE)
named("one_name_alone_below", [(4, "names", {}), (5, "names", {"alone": 1})], T4, who=PEOPLE)
named("one_name_alone_beside", [(4, "names", {}), (5, "names", {"alone": 1, "alone_beside": True})], T4, who=PEOPLE)
named("two_names_alone_below", [(4, "names", {"gap": 1}), (5, "names", {"gap": 1, "alone": 2})], T3, who=PEOPLE)
named("newer_names_join", [(4, "names", {"who": PEOPLE[:4]}), (5, "names", {"who": PEOPLE}), (6, "names", {"who": PEOPLE[1:]})], T4, who=PEOPLE)
named("a_list_then_days_across", [(4, "list", {}), (5, "days", {}), (6, "days", {"gap": 1})], T3)
named("days_across_then_a_list", [(4, "days", {}), (5, "days", {}), (6, "list", {})], T3)
named("one_month_the_other_way_round", [(4, "names", {}), (5, "days", {}), (6, "names", {})], T3)
named("one_month_days_down", [(4, "days", {"extra": "CAP"}), (5, "names", {}), (6, "days", {"extra": "CAP"})], T3)
named("a_list_among_names_across", [(4, "names", {}), (5, "list", {}), (6, "names", {"gap": 1})], T4, who=PEOPLE, heads=("DATE", "DRIVER"))
named("all_three_ways", [(4, "names", {}), (5, "list", {}), (6, "days", {})], T3)


named("a_list_with_typed_dates", [(4, "names", {}), (5, "list", {"us": True}), (6, "names", {})], T3)


HOUSE = ["DATE", "BIRDS", "DEAD", "FEED", "EGGS", "NOTE"]


def house_rows(rnd, start, n):
    return [[start + DAY * i, 5000 - 3 * i, rnd.randint(0, 6), rnd.randint(200, 300), rnd.randint(3000, 4800), rnd.choice([None, None, "hot day", "power cut"])] for i in range(n)]


@CASES.append
def one_sheet_for_each_house(w):
    out = []
    for n in range(1, 5):
        rows = house_rows(w.rnd, D(2026, 5, 1), 40)
        w.sheet(f"HOUSE {n}").table(1, 1, HOUSE, rows)
        out += [r + [f"HOUSE {n}"] for r in rows]
    w.want(HOUSE + ["Sheet"], out)


@CASES.append
def one_sheet_for_each_branch(w):
    """A title each, one heading written differently, a summary sheet that is no branch."""
    out = []
    for n in ("North", "Harbour", "Old Town", "Airport"):
        rows = house_rows(w.rnd, D(2026, 5, 1), 25)
        s = w.sheet(n)
        s.put(1, 1, f"{n.upper()} BRANCH", bold=True)
        s.table(3, 1, HOUSE, rows)
        out += [r + [n] for r in rows]
    s = w.sheet("Summary")
    sums = [[n, w.rnd.randint(1, 99), w.rnd.randint(100, 999)] for n in ("North", "Harbour", "Old Town", "Airport")]
    s.table(1, 1, ["BRANCH", "STAFF", "RENT"], sums)
    w.want(HOUSE + ["Sheet"], out)
    w.want(["BRANCH", "STAFF", "RENT"], sums)


@CASES.append
def purchase_and_sales_stay_two(w):
    h = ["DATE", "BILL", "PARTY", "ITEM", "QTY", "RATE"]
    for n in ("Purchase", "Sales"):
        rows = [[D(2026, 5, 1) + DAY * i, f"{n[0]}{i}", w.rnd.choice(NAMES), w.rnd.choice(ITEMS), w.rnd.randint(1, 9), w.rnd.randint(10, 99)] for i in range(20)]
        w.sheet(n).table(1, 1, h, rows)
        w.want(h, rows)


@CASES.append
def headings_again_after_a_note(w):
    """The same list goes on under a remark, with one heading changed."""
    out, rnd, s = [], w.rnd, w.sheet("HOUSE")
    a = house_rows(rnd, D(2026, 5, 1), 31)
    b = house_rows(rnd, D(2026, 6, 1), 20)
    s.table(1, 1, HOUSE, a)
    s.put(34, 1, "From 1 June write the feed in kilos")
    s.table(36, 1, HOUSE[:3] + ["KILOS"] + HOUSE[4:], b)
    w.want(HOUSE[:3] + ["KILOS"] + HOUSE[4:], a + b)
    w.wants[-1]["also"] = {"KILOS": ["FEED"]}


SIZES = ["DATE", "SLIP", "PARTY", "JUMBO", "SMALL", "MEDIUM", "LARGE", "KG", "AMOUNT"]


def renamed_month(called, names, at, months=(4, 5, 6, 7)):
    """`names`: {old: new} on the sheet of month `at` only."""
    def f(w):
        rnd, out = w.rnd, []
        for m in months:
            s = w.sheet(f"{MON[m - 1]} 26")
            h = [names.get(x, x) if m == at else x for x in SIZES]
            rows = [[D(2026, m, 1 + i // 2), m * 1000 + i, rnd.choice(NAMES)] + [rnd.randint(1, 60) for _ in range(4)] + [rnd.randint(300, 900), rnd.randint(4000, 9000)] for i in range(40)]
            s.table(1, 1, h, rows)
            out += [r + [D(2026, m, 1)] for r in rows]
        last = months[-1] == at
        w.want([names.get(x, x) if last else x for x in SIZES] + ["Month"], out)
        w.wants[-1]["also"] = {(b if last else a): [a if last else b] for a, b in names.items()}

    f.__name__ = called
    CASES.append(f)


FOUR = {"JUMBO": "JB", "SMALL": "S", "MEDIUM": "M", "LARGE": "L"}
renamed_month("four_sizes_renamed_in_the_middle", FOUR, 6)
renamed_month("four_sizes_renamed_at_the_end", FOUR, 7)
renamed_month("four_sizes_renamed_at_the_start", FOUR, 4)
renamed_month("one_unit_renamed", {"KG": "KILOS"}, 5)
renamed_month("three_headings_renamed", {"PARTY": "SOLD TO", "KG": "WT", "LARGE": "BIG"}, 6)


LIST = ["DATE", "SLIP", "PARTY", "ITEM", "QTY"]


def parts_of_months(called, sheets, file=None, month=True):
    """`sheets`: (name, month, first day, last day, month the sheet stands for)."""
    def f(w):
        if file:
            w.books.clear()
            w.new(file)
        rnd, out, no = w.rnd, [], 100
        for name, m, a, b, of in sheets:
            rows = []
            for d in range(a, b + 1):
                for _ in range(rnd.randint(1, 3)):
                    day = D(2026, m, 1) + DAY * (d - 1)
                    rows.append([day, no, rnd.choice(NAMES), rnd.choice(ITEMS), rnd.randint(1, 50)])
                    no += 1
            w.sheet(name).table(1, 1, LIST, rows)
            out += [r + [D(2026, of, 1)] for r in rows]
        w.want(LIST + ["Month"], out)

    f.__name__ = called
    CASES.append(f)


parts_of_months("half_months_among_months", [("Mar", 3, 1, 31, 3), ("Apr 1-15", 4, 1, 15, 4), ("Apr 16-30", 4, 16, 30, 4), ("May", 5, 1, 31, 5), ("Jun", 6, 1, 30, 6)])
parts_of_months("half_months_other_words", [("Mar", 3, 1, 31, 3), ("1-15 Apr", 4, 1, 15, 4), ("16-30 Apr", 4, 16, 30, 4), ("May", 5, 1, 31, 5)])
parts_of_months("half_months_at_the_end", [("Mar", 3, 1, 31, 3), ("Apr", 4, 1, 30, 4), ("May 1-15", 5, 1, 15, 5), ("May 16-31", 5, 16, 31, 5)], file="Slips 2026.xlsx")
parts_of_months("two_months_on_a_sheet", [("Jan-Feb", 1, 1, 58, 1), ("Mar-Apr", 3, 1, 60, 3), ("May-Jun", 5, 1, 60, 5)])
WORDS = {
    "portuguese": "Janeiro Fevereiro Março Abril Maio Junho Julho Agosto Setembro Outubro Novembro Dezembro",
    "spanish": "Enero Febrero Marzo Abril Mayo Junio Julio Agosto Septiembre Octubre Noviembre Diciembre",
    "french": "Janvier Février Mars Avril Mai Juin Juillet Août Septembre Octobre Novembre Décembre",
    "german": "Januar Februar März April Mai Juni Juli August September Oktober November Dezember",
    "indonesian": "Januari Februari Maret April Mei Juni Juli Agustus September Oktober November Desember",
}
for lang, x in WORDS.items():
    x = x.split()
    parts_of_months(f"months_in_{lang}", [(x[m - 1], m, 1, 25, m) for m in (4, 5, 6, 7)])
parts_of_months("months_in_words_and_numbers", [(f"{m:02} {WORDS['portuguese'].split()[m - 1]}", m, 1, 25, m) for m in (3, 4, 5, 6)])


parts_of_months("numbers_of_months_at_the_end", [(f"LOSSES {m:02}", m, 1, 25, m) for m in (4, 5, 6, 7)])


def across_mix(seed):
    def f(w):
        rnd = w.rnd
        ms = rnd.choice([T3, T4, T3[:2]])
        who = rnd.sample(rnd.choice([WHO, PEOPLE]), rnd.randint(4, 6))
        a, months = rnd.randint(1, 8), []
        kinds = rnd.choice([["days"], ["names"], ["days", "names"], ["days", "list"], ["names", "list"], ["days", "names", "list"]])
        for m in range(a, a + rnd.randint(2, 4)):
            how = rnd.choice(kinds)
            o = {"gap": rnd.choice([0, 0, 1])}
            if how == "days":
                o |= {"day": rnd.choice(["date", "dm", "text", "dmy", "num"]), "weekday": rnd.random() < 0.2, "merged": rnd.random() < 0.8, "sums": rnd.random() < 0.8, "month_total": rnd.random() < 0.3}
                if rnd.random() < 0.2:
                    o |= {"one": True, "day": rnd.choice(["dm", "dmy"])}
            elif how == "names":
                o |= {"weeks": rnd.random() < 0.4, "alone": rnd.choice([0, 0, 1]), "alone_beside": rnd.random() < 0.4, "merged": rnd.random() < 0.8}
            months.append((m, how, o))
        report(w, months, ms, who=who, heads=(rnd.choice(["DATE", "DAY"]), rnd.choice(["MACHINE", "NAME", "UNIT"])), days=rnd.choice([None, 20]))

    f.__name__ = f"across{seed}"
    return f


if __name__ == "__main__":
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 0
    first = int(sys.argv[3]) if len(sys.argv) > 3 else 1
    CASES += [across_mix(s) for s in range(first, first + n)]
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    for i, f in enumerate(CASES):
        w = W(f.__name__, random.Random(8000 + i))
        f(w)
        w.save(out)
    print(len(CASES), "cases")
