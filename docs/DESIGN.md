# Design

    database ──source──▶ Database ─┐
                                   ├─ find ──▶ Findings ──▶ sql  (one SELECT per report, per dialect)
    workbooks ──book──▶ Regions ───┘              │
                                                  ├──▶ run  (rows for any dates; fills a copy of the workbook)
                                                  └──▶ app  (setup, proof page, daily screens, typed columns, history)

| Crate | Does | Must not |
|---|---|---|
| `model` | shared types: `Database`, `Region`, `Finding`, rule language (`Expr`, `Pred`, `RowRule`) | depend on others |
| `eval` | runs a `RowRule` + `Expr`s on a `Database` in memory; the meaning of the rule language | search |
| `book` | workbook → `Region`s (any layout), and writing values back into a copy of the workbook in place | know about databases |
| `source` | SQL Server, MySQL, PostgreSQL, SQLite, folder of CSV/XLSX, Tally export → `Database`; read-only guard | write |
| `find` | `Database` + `Region`s → `Finding`s | use names as proof; names only break ties |
| `sql` | `Finding` → one parameterised SELECT per dialect, whose result equals `eval` | |
| `engine` | the program: `inspect`, `find`, `run`, `score`, and the local app | |

## What "right" means
A rule is right when it holds on dates it was not fitted on. The finder keeps the latest quarter of the dates (at least one period) for itself, fits on the rest, and reports both scores. Among rules that fit equally well the simpler one wins. Confidence is calibrated on practice companies.

## Facts of real workbooks (design for these, all are common)
- Two or three stacked heading rows, merged cells, a title above, totals between and under the rows, blank rows, notes at the side, hidden columns, helper sheets, several lists on one sheet.
- One sheet per month; day blocks side by side; a status column added every working day; one column per category.
- Headings that differ a little between sheets. Dates as text. Numbers as text. Codes with leading zeros. `-`, `NIL`, `N/A` for blank. Trailing spaces and case changes.
- Rows typed by hand that no rule explains (a few percent), rows deleted by hand, typing mistakes, rows pasted twice.
- Values that were true on the day and were changed in the database since.
- Rules that changed on some date. A code merged into another. A filter nobody wrote down (`only gold`, `not cancelled`, `only our company`).
- Columns that are typed and only look like a rule (a serial number, always the same word, close to a date).
- Yesterday's work reported today, and Monday covering Saturday and Sunday.
- Numbers rounded, in other units, or net of another; text assembled from pieces; codes shown as words.

## Facts of old databases
- No foreign keys declared; short cryptic names; spaces after text in fixed-width columns; date with time 00:00; a year or company code as part of every key; one table that holds every kind of code list, told apart by a type column; one movement table with every kind of transaction; flags `Y`/`N`; soft deletes; a copy of the same column in several tables; tables with millions of rows; dozens or hundreds of tables that do not matter.
