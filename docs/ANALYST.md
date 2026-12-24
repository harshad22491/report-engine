# Setting up with an analyst
The automatic finder (`crates/find`) sets a company up without help. The second way: an analyst, usually an AI on the developer's own PC, writes one SELECT per report, and `engine prove` checks it against the old workbooks. The daily app runs the proven SELECT and never needs an AI. `engine setup` prints what to type; the method is `analyst/SKILL.md`; the code is `crates/prove`.

## What proves a rule
- The latest quarter of each report's dates (at least one; every fourth line when a report has no dates) is kept aside. `open` leaves those lines out of everything it writes; `prove` gives a percentage for them and no example. The database itself is not cut: it holds the later dates too, as it will in daily use.
- A `sql` column is accepted when it is right on 95% of the lines kept aside (one slip is allowed among 8 lines, two among 20) and 85% of the open ones, clearly beats shuffled lines, its misses are not the same step again and again, and the SELECT names no single lines and copies no list from the workbook. Rows are accepted when 95% are found and at most 5% are extra on the kept dates, and one day asked alone gives the same as that day within the whole period.
- Asking again and again wears the kept dates out. `prove` counts versions and says so after 15.
- This stops an honest analyst from fooling itself. It is no lock: whoever runs commands on this PC could open the workbooks. The work folder's settings tell Claude Code not to read them, and the skill says so.

## What masking does
With `open --mask`, words of personal columns (chosen by name, and by holding many different words), every text that is in no harmless column, tax numbers and numbers of ten or more digits are replaced in all that `open`, `ask`, `where` and `prove` show. One word always becomes the same made-up word, so tables still join; `ask`, `where` and the definitions accept the made-up words. `--scale` multiplies columns with decimals by one hidden number.

## What masking does not hide
- Table and column names, headings, sheet names and workbook names, among them headings that are names (a ledger, a branch).
- Words of one or two letters, initials, titles (`Mr`, `Ltd`), common words, and short codes such as `SK` for a person.
- Text columns the choice took for harmless: short lists of up to 30 values under a name that says nothing. `open` lists them; a person must look, and use `--hide TABLE.COLUMN`.
- Dates, ages, document numbers, quantities and all whole numbers. A person can be recognised by a date and an amount. `--scale` is a light veil: columns of whole numbers are not changed, and whoever knows one real amount, or finds a scaled column beside a plain one, can work out the hidden number.
- How often a value occurs: the biggest customer is still the biggest.
- What a SELECT works out: single letters of a name, its length, comparisons. An analyst who wants to get at a name can.
- The statements themselves are kept in `queries.log`, with the made-up words as typed.
Masked data is still the client's data. Masking lowers the harm of a slip; it does not replace the client's written yes.

## Where things are
The work folder holds what the analyst may see. The address of the database (with its password, if it has one), the place of the workbooks, the meaning of the made-up words and an index of values are in `~/.report-engine/<id>`, readable by this account only; `REPORT_ENGINE_HOME` moves it. Delete both folders when the set-up is done.
