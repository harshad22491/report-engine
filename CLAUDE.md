# Report engine
Give it read access to a company's database and the Excel files its staff fill in by hand. It finds the rule behind every column, says which columns people type, lists mistakes in the old files, and becomes the app that fills those files from then on. Nobody writes a query. Everything runs on the customer's PC; nothing is sent anywhere.

Read `docs/DESIGN.md` before changing anything. Shared types: `crates/model` (the only thing crates share; change it only with the coordinator's agreement).

Rules that never bend
- A customer's database is only read: one SELECT at a time, time limit, row limit.
- A wrong rule said with confidence is ten times worse than "I could not find it".
- No company's names, codes, tables or rules in the code. If a fix mentions a word from one test company, it is the wrong fix.
- Values a person might own (rows, names, codes) never go to logs.
- This repository is public and holds code only: no data files, made-up ones included. Tests make what they need when they run.
- No network calls except to the database the user named and the local page.

Commands: `cargo test --workspace`; use your own `CARGO_TARGET_DIR` when several people build at once. `cargo fmt` before you finish. Practice companies are kept outside git in `bench/dev/`; format in `docs/BENCH.md`.
