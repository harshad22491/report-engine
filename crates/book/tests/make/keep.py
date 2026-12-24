"""python3 keep.py <program folder> <work folder>: a workbook with everything on it, filled, and what must survive.

Charts, pictures, rules, lists of choices, names, tables, notes, print areas and links are checked in the XML; totals
are worked out by LibreOffice and compared with sums made here.
"""
import datetime as dt
import json
import os
import re
import struct
import subprocess
import sys
import zipfile
import zlib

import openpyxl
from openpyxl.chart import BarChart, LineChart, Reference
from openpyxl.comments import Comment
from openpyxl.drawing.image import Image
from openpyxl.formatting.rule import CellIsRule, FormulaRule
from openpyxl.styles import Font, PatternFill
from openpyxl.workbook.defined_name import DefinedName
from openpyxl.worksheet.datavalidation import DataValidation
from openpyxl.worksheet.table import Table

programs, work = sys.argv[1:3]
os.makedirs(work, exist_ok=True)
bad = 0
done = 0


def ok(name, yes, note=""):
    global bad, done
    done += 1
    if not yes:
        bad += 1
        print("WRONG", name, note)


def png(path):
    chunk = lambda k, d: struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
    raw = b"".join(b"\0" + b"\x30\x60\x90" * 16 for _ in range(16))
    open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 16, 16, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))


def month(ws, y, m, n, before=None, table=False):
    ws["A1"] = "Sales register"
    ws["F1"] = dt.date(y, m, 1)
    ws["F1"].number_format = "mmm yyyy"
    ws["A2"] = "Opening"
    ws["E2"] = f"='{before[0]}'!E{before[1]}" if before else 1000
    head = ["DATE", "BILL", "ITEM", "QTY", "RATE", "VALUE", "SO FAR"]
    for c, h in enumerate(head, 1):
        ws.cell(4, c, h).font = Font(bold=True)
        ws.cell(4, c).fill = PatternFill("solid", fgColor="FFCC99")
    for i in range(n):
        r = 5 + i
        ws.cell(r, 1, dt.date(y, m, 1 + i)).number_format = "dd-mm-yy"
        ws.cell(r, 2, f"B{m}{i:03}")
        ws.cell(r, 3, ["Bolt", "Nut", "Washer"][i % 3])
        ws.cell(r, 4, 10 + i * 3)
        ws.cell(r, 5, 2.5 + i).number_format = "0.00"
        ws.cell(r, 6, f"=D{r}*E{r}").number_format = "#,##0.00"
        ws.cell(r, 7, f"=SUM(F$5:F{r})")
    e = 5 + n - 1
    t = e + 2 if table else e + 1
    ws.cell(t, 3, "TOTAL").font = Font(bold=True)
    ws.cell(t, 4, f"=SUM(D5:D{e})")
    ws.cell(t, 6, f"=SUM(F5:F{e})")
    ws.cell(t + 1, 3, "Closing")
    ws.cell(t + 1, 5, f"=E2+F{t}")
    ws.cell(t + 3, 1, "Checked by")
    for c, w in zip("ABCDEFG", (11, 9, 22, 7, 8, 13, 13)):
        ws.column_dimensions[c].width = w
    ws.freeze_panes = "A5"
    ws.conditional_formatting.add(f"D5:D{e}", CellIsRule(operator="greaterThan", formula=["30"], fill=PatternFill("solid", bgColor="FFC7CE")))
    ws.conditional_formatting.add(f"A5:G{e}", FormulaRule(formula=['$C5="Nut"'], font=Font(italic=True)))
    v = DataValidation(type="list", formula1="Items", allow_blank=True)
    v.add(f"C5:C{e}")
    ws.add_data_validation(v)
    ws.print_area = f"A1:G{t + 3}"
    ws.print_title_rows = "4:4"
    ws["B5"].comment = Comment("ask for the copy", "office")
    ws["B6"].hyperlink = "https://example.com/bill"
    ch = BarChart()
    ch.add_data(Reference(ws, min_col=6, min_row=4, max_row=e), titles_from_data=True)
    ch.set_categories(Reference(ws, min_col=2, min_row=5, max_row=e))
    ws.add_chart(ch, "I4")
    if table:
        x = Table(displayName=f"Bills{m}", ref=f"A4:G{e}")
        ws.add_table(x)
    return e, t


def make(path, table):
    wb = openpyxl.Workbook()
    s = wb.active
    s.title = "Summary"
    items = wb.create_sheet("Items list")
    for i, x in enumerate(["Bolt", "Nut", "Washer"], 1):
        items.cell(i, 1, x)
    items.sheet_state = "hidden"
    wb.defined_names["Items"] = DefinedName("Items", attr_text="'Items list'!$A$1:$A$3")
    at, before = {}, None
    for m, n in ((6, 8), (7, 11)):
        name = f"{['JUN', 'JUL'][m - 6]} 26"
        e, t = month(wb.create_sheet(name), 2026, m, n, before, table)
        at[name] = (e, t)
        before = (name, t + 1)
    for i, (name, (e, t)) in enumerate(at.items()):
        s.cell(4 + i, 1, name)
        s.cell(4 + i, 2, f"='{name}'!F{t}")
        s.cell(4 + i, 3, f"=SUMIF('{name}'!C5:C{e},\"Nut\",'{name}'!D5:D{e})")
        s.cell(4 + i, 4, f"='{name}'!E{t + 1}")
    s["A1"] = "Summary of sales"
    s["A3"], s["B3"], s["C3"], s["D3"] = "MONTH", "VALUE", "NUTS", "CLOSING"
    wb.defined_names["JulyQty"] = DefinedName("JulyQty", attr_text=f"'JUL 26'!$D$5:$D${at['JUL 26'][0]}")
    png(work + "/logo.png")
    s.add_image(Image(work + "/logo.png"), "F1")
    ln = LineChart()
    ln.add_data(Reference(wb["JUL 26"], min_col=4, min_row=4, max_row=at["JUL 26"][0]), titles_from_data=True)
    s.add_chart(ln, "F6")
    wb.save(path)
    return at


def fill(path, to, change):
    regions = json.loads(subprocess.run([programs + "/regions", "--json", path], capture_output=True, text=True).stdout)
    r = next(r for r in regions if r["layout"] == "SheetPerPeriod")
    names = [f["heading"] for f in r["fields"]]
    v = lambda x: "Null" if x is None else {"Date": x.isoformat()} if isinstance(x, dt.date) else {"Text": x} if isinstance(x, str) else {"Num": x} if isinstance(x, float) else {"Int": x}
    r["rows"] = [{"cells": [{"value": v(n.get(h)), "at": "", "formula": False} for h in names]} for n in change]
    json.dump(r, open(work + "/region.json", "w"))
    p = subprocess.run([programs + "/fill", path, work + "/region.json", to], capture_output=True, text=True)
    ok("fill " + to, p.returncode == 0, p.stdout + p.stderr)
    return p.returncode == 0


def calc(path):
    subprocess.run(["soffice", f"-env:UserInstallation=file://{os.path.abspath(work)}/profile", "--headless", "--convert-to", "xlsx:Calc MS Excel 2007 XML", "--outdir", work + "/calc", path], capture_output=True)
    return openpyxl.load_workbook(work + "/calc/" + os.path.basename(path), data_only=True)


def rows(ws):
    return [[c.value for c in r] for r in ws.iter_rows(min_row=5, max_col=7) if isinstance(r[0].value, dt.datetime)]


for table in (False, True):
    tag = "table" if table else "plain"
    src = f"{work}/{tag}.xlsx"
    at = make(src, table)
    e, t = at["JUL 26"]
    # five more bills in the last month
    new = [{"DATE": dt.date(2026, 7, 20 + i), "BILL": f"N{i}", "ITEM": "Nut", "QTY": 100 + i, "RATE": 1.5, "Month": dt.date(2026, 7, 1)} for i in range(5)]
    to = f"{work}/{tag}_more.xlsx"
    if fill(src, to, new):
        a, b = zipfile.ZipFile(src), zipfile.ZipFile(to)
        ok("no broken file", b.testzip() is None)
        same = [n for n in a.namelist() if n in b.namelist() and a.read(n) == b.read(n)]
        june = "xl/worksheets/sheet3.xml"
        for n in a.namelist():
            if re.search(r"media|styles|theme|sheet2.xml|sheet3.xml|drawing1.xml|sharedStrings|_rels", n) and "workbook.xml.rels" not in n:
                ok(f"{tag} untouched {n}", n in same)
        w = openpyxl.load_workbook(to)
        ws = w["JUL 26"]
        n = e + 5
        ok(f"{tag} rules", {str(k.sqref) for k in ws.conditional_formatting} == {f"D5:D{n}", f"A5:G{n}"}, [str(k.sqref) for k in ws.conditional_formatting])
        ok(f"{tag} choices", [str(d.sqref) for d in ws.data_validations.dataValidation] == [f"C5:C{n}"], [str(d.sqref) for d in ws.data_validations.dataValidation])
        ok(f"{tag} name", w.defined_names["JulyQty"].attr_text == f"'JUL 26'!$D$5:$D${n}", w.defined_names["JulyQty"].attr_text)
        ok(f"{tag} print area", ws.print_area.replace("$", "").endswith(f"A1:G{t + 5 + 3}"), ws.print_area)
        ok(f"{tag} note", ws["B5"].comment is not None and ws["B6"].hyperlink is not None)
        charts = "".join(b.read(x).decode() for x in b.namelist() if "charts/chart" in x)
        ok(f"{tag} chart", f"$F$5:$F${n}" in charts and f"$D$5:$D${n}" in charts, re.findall(r"<(?:c:)?f>(.*?)<", charts))
        if table:
            ok("table range", [x.ref for x in ws.tables.values()] == [f"A4:G{n}"], [x.ref for x in ws.tables.values()])
        ok(f"{tag} look", ws.cell(n, 1).number_format == "dd-mm-yy" and ws.cell(n, 5).number_format == "0.00")
        c = calc(to)
        x = rows(c["JUL 26"])
        ok(f"{tag} rows", len(x) == 16, len(x))
        total = sum(r[3] * r[4] for r in x)
        ok(f"{tag} total", abs(c["JUL 26"].cell(t + 5, 6).value - total) < 1e-6, (c["JUL 26"].cell(t + 5, 6).value, total))
        ok(f"{tag} running", abs(x[-1][6] - total) < 1e-6)
        ok(f"{tag} summary", abs(c["Summary"]["B5"].value - total) < 1e-6 and c["Summary"]["C5"].value == sum(r[3] for r in x if r[2] == "Nut"), [c["Summary"][k].value for k in ("B5", "C5")])
        june_closing = c["JUN 26"].cell(at["JUN 26"][1] + 1, 5).value
        ok(f"{tag} closing", abs(c["Summary"]["D5"].value - june_closing - total) < 1e-6)
    # a month that has no sheet yet
    new = [{"DATE": dt.date(2026, 8, 1 + i), "BILL": f"A{i}", "ITEM": "Bolt", "QTY": 7, "RATE": 2.0 + i, "Month": dt.date(2026, 8, 1)} for i in range(14)]
    to = f"{work}/{tag}_next.xlsx"
    if fill(src, to, new):
        w = openpyxl.load_workbook(to)
        ok(f"{tag} sheet", w.sheetnames == ["Summary", "Items list", "JUN 26", "JUL 26", "AUG 26"], w.sheetnames)
        ws = w["AUG 26"]
        n = 4 + 14
        b = zipfile.ZipFile(to)
        ok(f"{tag} new rules", {str(k.sqref) for k in ws.conditional_formatting} == {f"D5:D{n}", f"A5:G{n}"}, [str(k.sqref) for k in ws.conditional_formatting])
        ok(f"{tag} new print area", ws.print_area is not None and ws.print_title_rows is not None)
        ok(f"{tag} new widths", ws.column_dimensions["C"].width == 22 and ws.freeze_panes == "A5")
        ok(f"{tag} opening", ws["E2"].value == f"='JUL 26'!E{t + 1}", ws["E2"].value)
        ok(f"{tag} title", ws["F1"].value == dt.datetime(2026, 8, 1), ws["F1"].value)
        charts = [b.read(x).decode() for x in b.namelist() if "charts/chart" in x]
        ok(f"{tag} new chart", any(f"'AUG 26'!$F$5:$F${n}" in x for x in charts), [re.findall(r"<(?:c:)?f>(.*?)<", x) for x in charts])
        ok(f"{tag} old charts", sum(f"'JUL 26'!$F$5:$F${e}" in x for x in charts) == 1)
        if table:
            ok("new table", [x.ref for x in ws.tables.values()] == [f"A4:G{n}"] and len({x for q in w.worksheets for x in q.tables}) == 3, [x.ref for x in ws.tables.values()])
        c = calc(to)
        x = rows(c["AUG 26"])
        total = sum(r[3] * r[4] for r in x)
        sheet = {str(r[2].value): r for r in c["AUG 26"].iter_rows(min_row=n + 1, max_col=7)}
        ok(f"{tag} new total", len(x) == 14 and abs(sheet["TOTAL"][5].value - total) < 1e-6, (len(x), sheet["TOTAL"][5].value, total))
        july = c["JUL 26"].cell(t + 1, 5).value
        ok(f"{tag} new closing", abs(sheet["Closing"][4].value - july - total) < 1e-6, (sheet["Closing"][4].value, july, total))
print(f"{done - bad}/{done} checks right")
