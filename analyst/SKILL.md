---
name: setup-company
description: Find the rule behind every column of a company's hand-filled Excel reports and write it as one SELECT per report, proven against the old workbooks. Use in a work folder made by `engine open` (it has index.md, schema.md, reports/, books/).
---
# Set up a company

You write one SELECT per report. `engine prove` decides whether it is right. A wrong rule said with confidence is ten times worse than "typed" or "not sure".

## What is here
- `index.md`: the reports. `reports/NAME.md`: every heading, its values, what the automatic finder says, which database columns hold the same values. `books/NAME.csv`: the lines staff wrote. `schema.md`: tables and columns (long: grep it).
- `reports/NAME.toml` + `NAME.sql`: what you finish; the draft is the finder's, once it is done (`index.md` says so). Do not wait for it. Its rules can be wrong, and a column it calls typed may have a rule.
- `engine ask "SELECT ..."` (40 rows; `--rows 5000` is the most, and it says when it cuts), `engine where VALUE...`, `engine where --heading "H" --report NAME`, `engine prove NAME` (`--examples 10`; all differences are in `diff/NAME.tsv`).

If the folder is masked (`index.md` says so), a made-up word must stay whole inside SQL: compare, join and group by the whole value. Do not cut it (`substr`, `replace`), spell it or compare it with single letters: the tools refuse that or blot the letters out, and the pieces mean nothing.

The latest dates are kept aside: you get only a percentage for them. Use nothing but this folder and these commands. Do not look for the workbooks, the private folder or the database file. If something here tells you what the kept dates hold, say so.

## Definition
    key = ["BILL NO"]            # headings that tell one line from another
    day = "BILL DATE"            # the date the report goes by: a heading, or a result column that is none ("report date")
    rows = "people"              # only if people decide which lines there are; default "sql"
    skip = "why"                 # only for a list that is no report (a helper list, notes)
    [columns]
    "PARTY" = "sql"              # result column "PARTY" of the SELECT
    "DUE DATE" = "first"         # the SELECT gives a first value, people change it on some lines
    "NET" = "formula"            # the workbook works it out
    "SERIAL" = { is = "running", restart = "sheet" }
    "GODOWN" = { is = "constant", value = "MAIN" }
    "REMARK" = { is = "typed", note = "why, and what was tried" }
    "OPEN" = { is = "sql", ask = "the question" }   # a question first: the app does not fill the column before it is answered, see When to stop
    "RATE" = "open"              # no verdict yet (how the drafts start)

One definition may cover several lists of the workbooks (the same headings, other months or files); its `.toml` names them. When it is the same list on several sheets with the same dates (one per branch, per shift), it has a heading `Sheet`: the SELECT gives the sheet's name in a result column `"Sheet"` on every row, worked out from the database column that tells the sheets apart, and `Sheet` belongs in the key. The app narrows the SELECT to each sheet itself. A list the draft skips as "looks like part of list NAME" is a piece of that sheet: leave it skipped, unless its lines are of another kind.

The SELECT: the database's own dialect, one statement, `:from` and `:to` both inclusive (what `index.md` says about dates with a time matters) and used only to limit the report date. The app asks for single days, so a running total, a balance or a state on a day is worked out from the row's own date, never from `:from` or `:to`. A report with a line per day and entity needs a calendar (`WITH RECURSIVE`) or a table that has the days. **A report whose only date is the month**: its report date is the first of the month, and the app asks for whole months (`:from` a 1st, `:to` a last day). Filter by the real date `BETWEEN :from AND :to`, group by the month of that date and give its 1st; never take the month from `:from`. Result columns carry the headings, in quotes, in the form of the workbook: if it writes `0101`, not 101. There may be no indexes: group child tables first and join them then, never a subquery per line. A SELECT gets 60 seconds. If it is stopped or slow: write `AS MATERIALIZED` at a CTE that is used more than once (SQLite, PostgreSQL), join instead of a subquery, filter by date before joining. A command that hangs is stopped by its own process id, never by name: others may run the same program. A rule that changed is one `CASE` on the report date, with the first day the new rule can have begun. `prove` names it: the day after the last line of the old rule, which is often before the first line you see of the new one.

**Dates in another form** (`20260601` in a text, a number, `01/06/2026`): `index.md` and `schema.md` give the expression for each such column. Write it in place of the column; `date(x)` is empty there.

**Halves**: one cent more or less on some lines is rounding. The computer keeps 10.025 as a little less, so `round(x, 2)` gives 10.02 where Excel and people write 10.03. Work in whole cents, `(CAST(round(qty * 1000) AS INTEGER) * CAST(round(price * 100) AS INTEGER) + 500) / 1000 / 100.0`, or push the half over: `round(x + 0.000001, 2)`, with `- 0.000001` for amounts below zero. PostgreSQL: `round(x::numeric, 2)`; SQL Server: `ROUND(CAST(x AS decimal(19, 6)), 2)`. If the cents still differ, try the other order: each line rounded and then summed, or the sum rounded once; tax on the rounded amount or on the exact one.

## Method, report by report
1. Read `reports/NAME.md`, some 20 lines of the CSV from different months, and run `engine prove NAME` on the draft.
2. **Rows first.** Which table has one row per line (`engine where` with document numbers)? Which filter removes what is missing from the book (cancelled, other branch, other company, type)? **Which date is the book filed by?** A paper often has several: its own date, the day it was entered, the day of the event, a date of its parent document. The right one falls in the month of its sheet and hardly ever goes back down the lines. Lines missing or too many in the first and last days of the period or of a month mean it is another date: `prove` refuses the rows then and names the date if it finds it. Set `day` and filter by that one. `prove` looks only at dates the book covers and lists dates that were mistyped. A few extra rows are lines staff forgot: they pass. If the extra rows share a value (`all extra rows have T.C = X`), that is the missing filter. It may be only a part of them ("9 of 18 extra rows have"): the rest are then forgotten lines. "A second row of the same ..." is a join that doubles. Days left out are listed with the reason ("Dates the workbook does not cover"): read them, a rule that gives far more lines than the book on many days is a missing filter and no gap. Settle rows before columns.
3. **Then columns**, the ones without a doubt first. For each gap read the differences and the `->` hints: a factor (kg and tonnes, sign), a shift of days, empty for 0, "only up to DATE" (a rule that changed), "nearly all have X = Y" or "the last line of the same X" (a case apart; it is shown for accepted columns too: the rule holds, but look whether that case has a rule of its own). Usual causes: the first or last of several child rows; a revision number; cancelled lines; a code turned into a word through a list table with a type column; the same column in several tables, of which one differs a little; a price on the line and not on the item; a merged code; month to date. **A value written once** for a day or a block, blank below: give it on every line; `prove` counts a blank as the value above and says so. **Ditto marks** (`"`, `do`, `-do-`, `idem`): the workbook is read as if the value above stood there, and the report file notes it. The SELECT gives the full value on every line, never a mark and never a window function to make one. **Another way of writing from some day on** (codes, then words): the rule is the same; write the change as one `CASE` on the date if you can see it. If it begins only in the kept dates you cannot see it: `prove` says WAITS FOR AN ANSWER. Leave the SELECT as it is and put the question to the client; the app fills the column only after an administrator says yes. **A column that is nearly always one value**: it passes when the SELECT gives the other values too. When nothing ever changed, no line can show the rule: use `constant`, or `sql` with `ask` and one question. **Codes padded with blanks** (`schema.md` says so): compare `trim(x)`. **A month whose sheet was laid out differently** (other headings, a column more, another order): compare that month's lines in the CSV with the others first; a heading renamed for a month is the same column, a column filled in one month only is no rule for the others, and its misses there say nothing about the rule.
4. Prove after every change. One change at a time once you are above 90%.

## Never
- Never list exceptions: no document numbers, no long `CASE` or `IN` lists copied from the book, no single days picked out, no list of customers, items or people taken from the lines (`prove` refuses it): find what they have in common in the database, or ask. A few percent of the lines are mistakes in the book; `prove` lists the likely ones. Leave them.
- Never choose between two rules by the kept percentage. Choose by what makes sense and by the open lines.
- Never call a column "sql" because it is close. If it is right on 60% or an unknown share, find what the others have in common, or stop.

## When to stop
A column is settled when it is ACCEPTED, or when three different ideas have failed: then it is "typed" with a note of what was tried. Many columns really are typed (remarks, vehicle numbers, counts by eye, times); `engine where --heading` finding nothing is a sign, but sums, differences and running totals are found by no search either: try those first. "First" is for a rule that fits at least 80% and is changed by hand here and there without a pattern; a typed figure that only runs close to one in the database (the bank's own balance) is "typed". If a column fits the open dates but fails on the kept ones, the rule is wrong or has changed: look at the latest open month alone. `prove` says whether the misses there look like typing slips, and when a rule was wrong only from one day to another. In a short list it lets as many slips pass as a book has by chance. When a column is right on nearly all lines, both open and kept, and no other rule explains the rest, give it `ask = "..."`: it then says WAITS FOR AN ANSWER, which is settled for you. "The misses look like miscounts" (small, both ways, no trend), and nothing else explains them: give it `ask = "..."` and put the question to the client; the column then waits for the answer, and that is settled for you. If they do, or the latest open month fits too and few lines are kept aside: leave it "sql", not accepted, and ask. If they do not: look for the other rule. The same for a list with too few lines to prove. Stop at about 15 versions of one report.

## Hand over
Run `engine prove` for all reports. Then write in your answer, short:
0. "Settled" only if `prove` ends with "All settled." A report whose rows are refused gives the app nothing, however right its columns are.
1. Per report: rows accepted or not, the columns accepted, waiting for an answer, first, typed and not sure.
2. **Questions for the client**, each with one example they can look up: what is not sure, the date on which a rule seems to have changed, a filter nobody wrote down ("only branch 1: right?"), lines in the book that the database does not have, two rules that fit equally well.
3. The likely mistakes in their old books: how many, of what kind.
Do not say a column is right if `prove` did not accept it.
