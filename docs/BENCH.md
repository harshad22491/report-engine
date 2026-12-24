# Practice and exam companies
Kept on the developer's machine only, never in git. One folder per company:

    company.toml     name, trade, one line on each report
    db.sqlite        the whole database as it stands on the last day (types declared as in a real one)
    books/           workbooks as staff left them, covering the first dates only
    exam/            NOT given to the engine:
      books/         the same reports, correctly filled, for the later dates
      answers.json   see below
    make.py          builds everything above from a fixed seed (python3, standard library + openpyxl)

`answers.json`: 
    {"reports":[{"name":"Dispatch register","workbook":"Dispatch.xlsx","sheets":["*"],
      "train":["2026-07-01","2026-09-30"],"exam":["2026-10-01","2026-10-31"],
      "key":["CHALLAN NO"],
      "columns":[{"heading":"PARTY","source":"db","rule":"customer.name via order"},
                 {"heading":"REMARK","source":"typed"},
                 {"heading":"NET","source":"formula"}],
      "exam_rows":[{"DATE":"2026-10-01","CHALLAN NO":"D-1041","PARTY":"..."}]}],
     "planted":[{"workbook":"Dispatch.xlsx","at":"Jul!F17","kind":"DigitsSwapped","right":1540}]}

`source` is one of `db`, `db+typed` (first value from the database, changed on some rows), `typed`, `formula`, `constant`, `running`, `blank`. For a cross layout, `exam_rows` holds one row per entity and date, with the measures as columns, and only cells that are not blank.

The engine passes a column when at least 98% of its exam cells are right on the rows both sides have; a report's rows pass when at least 98% are found and no more than 2% are extra. Naming a rule for a typed column, or a rule that scores under 90%, counts as a confident wrong answer, worth minus ten.
