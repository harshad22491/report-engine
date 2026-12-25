# Setting up a client in one day
For the developer who sells this. From the first visit to the first Generated workbook, with less than two hours of your own work; the AI does the rest while you do something else. The two hours are a plan, not a measurement: note the times at your first client and correct this page.

Everything here was run on Linux against made-up companies, except what is marked **[untested]**. Nothing has been run on a real Windows PC yet.

| When | What | Your time |
|---|---|---|
| Days before | Send the list in part 1 | 10 min |
| First hour | Check the login and the files, copy the tables, make the work folder | 25 min |
| Middle of the day | The AI writes one SELECT per report | 10 min, to look in |
| Afternoon | Ask the client its questions, final check | 30 min |
| Afternoon | Install, load, approve with the person who fills the file | 35 min |

## 1. Ask for these before you come
1. **A login that can only read**, for the one database. Their IT can use:

       -- SQL Server
       CREATE LOGIN report_reader WITH PASSWORD = '...';
       USE TheDatabase;
       CREATE USER report_reader FOR LOGIN report_reader;
       ALTER ROLE db_datareader ADD MEMBER report_reader;

       -- MySQL
       CREATE USER report_reader IDENTIFIED BY '...';
       GRANT SELECT ON the_database.* TO report_reader;

       -- PostgreSQL, inside the database
       CREATE ROLE report_reader LOGIN PASSWORD '...';
       GRANT USAGE ON SCHEMA public TO report_reader;
       GRANT SELECT ON ALL TABLES IN SCHEMA public TO report_reader;

   Tally: no login; see "When the client's books are in Tally". Else also the server's name, port and database name. On SQL Server older than 2012, `ALTER ROLE` is `EXEC sp_addrolemember 'db_datareader', 'report_reader'` **[untested]**.
2. **The old Excel files**, as staff keep them, with at least four months of entries: the latest quarter of the dates is kept aside for the check. The current file must be `.xlsx` or `.xlsm`. An `.xls` or `.xlsb` can be read but not filled: save it as `.xlsx` first.
3. **One person who fills the files**, for 30 minutes in the afternoon.
4. **A written yes**, if an AI may see their data. An email is enough:

   > You may let an AI service (name it) read our table names, the lines of the Excel files we gave you, and the results of read-only questions to our database, to set up our reports. For this the developer may keep a copy of the needed tables, without passwords, on their own PC until (date), and then delete it. Names of people are / are not to be masked.

   Without that yes, do not start the AI, masked or not. Masked data is still theirs. Read "What masking does not hide" in `ANALYST.md` before you promise anything.
5. **The hours in which the server is busy**, so that you and the app stay out of them.

Do one report well rather than five badly. Ask which file costs them the most time and begin there.

## 2. Prepare your own PC (once)
You need Rust, Node and Claude Code. In the repository:

    cd web && npm ci && npm run build && cd ..
    cargo build --release -p engine -p app

This makes `target/release/engine` and `target/release/report-engine-app`. Put `engine` on the PATH. `engine setup` prints the short form of what follows.

## 3. Copy the tables, make the work folder (at the client, or over their VPN)
The AI works on a copy, never on the client's server. Your PC must reach the database for the copy only. Copy the Excel files into a folder of their own, outside the work folder. Keep the address out of the command, because it holds the password:

    read -rs CLIENT_DB && export CLIENT_DB
    # type: mssql://report_reader:PASSWORD@SERVER:1433/TheDatabase
    engine copy --db env:CLIENT_DB

- MySQL is `mysql://...:3306/...`, PostgreSQL `postgres://...:5432/...`. Signs such as `@`, `/` or `#` in the password are written `%40`, `%2F`, `%23`.
- If it says that nobody vouches for the server's certificate, and the server is in the client's own network, add `?trust=yes` to the address.
- A line `NOTE:` says when the connection is not encrypted or uses old encryption. Tell the client's IT.
- "Only old encryption": see "Old servers" below.

This first command reads names and row counts only, no row. Choose the tables with the client's IT, then copy them outside the busy hours:

    engine copy --db env:CLIENT_DB --out copy.db --tables LIST.txt --books old-files --not 09:00-13:00
    unset CLIENT_DB

`LIST.txt` has one table in a line; `--all` takes every table. It asks one question at a time and rests after each. Small tables are read whole, big ones from where the old Excel files begin, with the older rows they point to. The limits (rows, GB, seconds) are in `engine copy`'s own help. If it stops, the same command goes on where it was; with more names it adds tables. Password columns are never read. `copy.db.txt` says what was left out, and why: read it. A definition that needs a table or a column that was left out cannot be written.

    engine open --db copy.db --books old-files --work client --mask

Leave `--mask` out only if the written yes covers names.

### Old servers
SQL Server 2008 to 2014 without its last updates knows only TLS 1.0. The Windows builds of `engine` and the app then go through the "ODBC Driver 17 for SQL Server" (free, from Microsoft; install it on the PC), in the same read-only way, and say on the screen that the encryption is old. On Linux build with `--features source/odbc`. If the driver is refused too, Windows itself has TLS 1.0 switched off. The right answer is always the same: their IT installs the SQL Server updates that bring TLS 1.2. Tested on Linux with drivers 17 and 18 against a server that was set to TLS 1.0 only; **[untested]** on Windows and on a real SQL Server that old.

Then read what it prints. **Check each list** against the file: number of lines, first and last date. With `--mask` it names the text columns that stay readable. Look through them, and run it again into a new folder with `--hide TABLE.COLUMN` for each one that names a person.

## 4. Let the AI work
    cd client
    claude
    /setup-company

It runs on your PC. It sees what is in the work folder (headings, table and column names, the lines of the old files without the dates kept aside) and the answers to its questions to the copy, 40 rows each unless it asks for more, never over 5,000. What it reads goes to the AI service. It does not reach the client's server: do not type the address in the terminal it runs in, and close the VPN. This is an agreement, not a lock: do not give it other permissions, and do not leave the old files beside it.

How long it takes was not measured on a real client. Look in once an hour. It ends with a list of what is settled and **questions for the client**.

## 5. Ask, then check yourself
Take its questions to the person who fills the file. Typical ones: "only branch 1, right?", "did the rate change on 1 April?", "these seven bills are not in your file: forgotten?". Give the answers to the AI and let it prove again.

Then, in your own terminal, from the folder above:

    engine prove --work client --out proven.json

This is the real check, on dates the AI never saw. Read it line by line. Do not argue with NOT ACCEPTED. `proven.json` holds real values of the client: never give it to an AI, never mail it, never put it in git.

## 6. Install the app on the client's PC
Build the Windows program on Linux (compiles, with ODBC in it; needs `gcc-mingw-w64-x86-64` and `rustup target add x86_64-pc-windows-gnu`):

    cargo build --release -p app --target x86_64-pc-windows-gnu

**[Untested on Windows.]** Under Wine the program started, read a file database and a PostgreSQL server, kept the password, made the workbooks and started again. Under Wine encrypted connections to SQL Server and MySQL stop after the first long answer. That is a fault of Wine 9: it asks for five bytes too many, and a program of 20 lines without our code stops at the same place. On real Windows this should not happen, but nobody has seen it. So before the first visit, try it on a Windows PC of your own against a SQL Server. There is no installer, no signature and no automatic start.

1. Make `C:\ReportEngine` and put `report-engine-app.exe` in it. Windows may warn about an unknown publisher.
2. Make a shortcut on the desktop to `C:\ReportEngine\report-engine-app.exe --open`. A black window stays open; closing it stops the app. For a start with Windows, put the shortcut in the folder that `shell:startup` opens.
3. Start it. The browser shows `http://127.0.0.1:4870`. The page opens on this PC only, not from other PCs.
4. The first page asks for the company, your name and a password of at least 10 characters. That makes you the administrator.
5. **Set up**, part 1: kind of database, server, name, password, then Connect. If it cannot connect, it says within half a minute what to check. A yellow box says when the connection is not encrypted or uses old encryption. The password goes to Windows' own store, for the Windows user who is signed in: always start the app as that user.
6. Open "Hours to leave the server alone, and the last copy" and fill in the busy hours.
7. **Set up**, part 2: add the same Excel files that you gave to `engine open`. Part 3: Load definitions, and choose `proven.json`. The app tests every rule again here.

A second company on one PC: a second folder, started with `--data C:\ReportEngine\other --port 4871`.

## 7. Approve, with the person beside you
On **Proof**, report by report:
- **Which one is right?** comes first, if it is there. For a few codes the old file goes another way than the database since some day. Ask the person who fills the file. "The database is right": filled from it. "The workbook is right": a person types those cells, or adds those rows by hand, and the rest comes from the database. "Ask later": workbooks can be made, and each one repeats the question. Until somebody answers, the rows are marked in Daily work and no workbook is made without a clear yes.
- **Which rows are in this report** first. Open "Rows that do not fit" and ask about three of them.
- **Proved**: in use already. Click one or two and compare the examples with the file.
- **Check this**: not used until an administrator says so. Look at "Where it does not agree". Accept it if the differences are slips in the old file, and write why. Else "Reject: people type it".
- **People type this**: ask whether that is true.

Under "People and settings" add the people who will use it, as users, and set how many days later a blank can still be filled. Only administrators can correct a saved value, with a reason.

Then **Daily work**: choose yesterday, type the open cells, Save, **Generate workbook**. If a window says "Look at this in the workbook", do that first. Open the file next to the one staff made for the same day and compare every column. That is the first Generated workbook. Let them keep both ways for a week.

Definitions written on the copy of part 3 are SQLite. The app then keeps a copy of its own on the client's PC, with the needed tables only: the screen says when it was read, and no workbook is made from a copy older than the date. (Definitions written in the server's own language ask the server for each day.) Each day it reads small tables whole and the last five weeks of the big ones; once a week it reads everything. If somebody changes an older row of a big table, it can take up to a week to be seen; "Read everything again" on Set up brings it at once.

## When the client's books are in Tally
Tally has no login and no tables. The engine reads it in one of two ways and lays the books out as plain tables, the same tables from both. The rest of this page stays as it is; only parts 1, 3 and 6 change as written here.

| | While Tally is open (best) | From exported files |
|---|---|---|
| Needs | Tally running with the company open, on the same PC or in the same network | Somebody who exports every day |
| New, altered and deleted vouchers | read by themselves each morning | only when somebody exports again |
| First reading | minutes; Tally is slow for others meanwhile | seconds |

### Switch it on in Tally
1. On the PC where Tally runs: F1 (Help) > Settings > Connectivity > Client/Server configuration. "TallyPrime acts as": **Both**. Port: **9000**. Accept, and let Tally start again.
2. Open the company and leave Tally at its first screen. While Tally shows a message or a question it may not answer.
3. From another PC, their IT must let port 9000 through the Windows firewall, for that one PC only. The port has no password: whoever reaches it can read the books, and change them. Never open it to the internet.

The engine sends Tally nothing but requests to export. All of them go through one place in the program that refuses anything else, and a test checks every request.

### Copy the books (instead of part 3)
    engine copy --db tally://PC:9000
    engine copy --db "tally://PC:9000/Company name" --out copy.db

The first names the companies that are open and reads no voucher. The second reads all books of one company; `--from 2025-04-01` begins later, with the balances of that day. Do it outside their busy hours. If it stops, the same command goes on where it was. Run it again another day and it reads only what changed. `copy.db.tally` beside the copy is what Tally gave: it holds the client's books, so delete it with the copy.

From files instead: in Tally, export **All Masters** and the **Day Book**, from the first day of the books, as **XML**, into one empty folder. Give that folder in place of the address: `engine copy --db EXPORTS --out copy.db`. Then `engine open --db copy.db ...` as in part 3.

### What the AI must know about the tables
Put this into the work folder's notes:
- `voucher.voucher_class` is Tally's own kind (Sales, Purchase, Receipt, ...), whatever the company calls its voucher types in `voucher_type`.
- Amounts keep Tally's sign: **minus is debit**. `debit` and `credit` hold the same without a sign. In a sale the lines of goods are plus, in a purchase minus.
- Quantities have no sign; `direction` is `in` or `out`. Godowns and batches are in `voucher_batch`, one line for each.
- **Cancelled** vouchers are in `voucher` with `is_cancelled = 'Yes'` and without lines. **Optional** ones are not in the books; they stand only in `voucher_optional`.
- `affects_accounts` is `No` for orders, delivery notes and the like. Leave them out of money.
- In `voucher_cost` every cost category adds up to the whole amount: choose one category before you add.
- A physical stock voucher is a count, not a movement.
- `hsn` and `gst_rate` say from which date they hold.
- There are no closing balances. Add the opening and the movements to the date.

### In the app (instead of steps 5 and 6 of part 6)
- **Kind: "Tally, while it is open"**, the computer, the port and the company's name. From then on the app reads that set of books only; if another company is open, it says so and reads nothing.
- Or **"Folder of CSV, Excel or Tally XML exports"**. Every day somebody exports into the same folder, replacing the old files, after the day's work is done. The app makes no workbook for a date that is newer than the files. A voucher deleted in Tally is gone only after its Day Book was exported again.
- With Tally open, the first look at a new date reads what changed. "Hours to leave the server alone, and the last copy" shows how many vouchers were new, altered and gone.
- If Tally is closed in the morning, the page says so. Open the company and press "Read it again".
- If somebody alters or deletes a voucher of a date whose workbook is made, that date says so. The workbook keeps its figures until an administrator takes the new ones.

### Untested against a real Tally
**All of this chapter.** It was walked through from the first copy to the month end against a stand-in that answers as Tally's documentation describes (two years, 18,000 vouchers), never against the program itself. At the first Tally client, before anything else, compare one month of the copy with Tally's own Sales Register, Trial Balance and Stock Summary. Look at these first:
- how long the first reading takes; a guess is ten minutes for 18,000 vouchers. Tally stands still for the others while it answers;
- opening bills and opening batches, HSN and GST rates;
- units such as "2 Box 5 Nos", and amounts in another currency;
- fields the company added itself (TDL): in files they come along, over the port perhaps not;
- Tally.ERP 9 (the menu is F12 > Advanced Configuration), Tally on a server with several users, and a company that was split by year. After a split, connect again;
- Tally in Education mode takes only the 1st, 2nd and 31st as last day: do not test with it.

## 8. When a report or a column stays open
- **One column is NOT SURE.** Load the report anyway. The app shows the column as "waiting" and people type it, as they do now. Tell the client which one it is.
- **The rows are NOT ACCEPTED.** Load it anyway. Nothing of it is used: Proof shows which rows are missing or too many. If the person beside you says that these are the right rows, an administrator says yes there, with the reason. If not, leave it: people add the rows by hand. The usual cause is a condition nobody wrote down: a branch, a type, a status, another date. Show the person five missing and five extra rows and ask what they have in common.
- **Too few old dates.** Ask for older files, or come back in a month.
- **Nothing in the database fits.** Then people type it. Say so; that is a right answer.
- Never list exceptions in the SELECT, never lower the bar, never accept a rule on Proof to get finished.

To change a rule later: change the `.sql` in the work folder, `engine prove`, load the new `proven.json`. What people typed stays. So does an answer to a question, as long as the SELECT and the question are the same or the question got smaller; else it is asked again.

## 9. Before you leave
- Everything typed is copied each night to `C:\ReportEngine\data\backups` (30 copies), which is on **the same disk**. Agree who copies that folder elsewhere.
- The `data` folder holds the client's figures. It belongs to them and stays there.
- On your PC, delete `copy.db` and the files beside it, the work folder, `proven.json`, the old files and the folder in `~/.report-engine` whose name is in `client/engine.id`, unless you agreed in writing to keep them for changes. Keep the `.sql` and `.toml` files only: they hold rules, but table names are the client's too.
- Leave a page with your phone number, the names of the administrators, and which columns are typed.

## Not tested yet
A real Tally, a real Windows PC, encrypted connections from Windows, "Sign in as the Windows user", SQL Server before 2017 (2017 was tested at compatibility level 110 and with TLS 1.0 only), the ODBC way on Windows, tables of more than 1.5 million rows with `engine copy` and of many millions through the daily copy, and the time a real client takes.
