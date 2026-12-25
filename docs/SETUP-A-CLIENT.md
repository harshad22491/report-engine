# Setting up a client in one day
For the developer who sells this. From the first visit to the first Generated workbook, with less than two hours of your own work; the AI does the rest while you do something else. The two hours are a plan, not a measurement: note the times at your first client and correct this page.

Everything here was run on Linux against made-up companies, except what is marked **[untested]**. Nothing has been run on a real Windows PC yet.

| When | What | Your time |
|---|---|---|
| Days before | Send the list in part 1 | 10 min |
| First hour | Check the login and the files, make the work folder | 25 min |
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

   Also the server's name, port and database name. On SQL Server older than 2012, `ALTER ROLE` is `EXEC sp_addrolemember 'db_datareader', 'report_reader'` **[untested]**.
2. **The old Excel files**, as staff keep them, with at least four months of entries: the latest quarter of the dates is kept aside for the check. The current file must be `.xlsx` or `.xlsm`. An `.xls` or `.xlsb` can be read but not filled: save it as `.xlsx` first.
3. **One person who fills the files**, for 30 minutes in the afternoon.
4. **A written yes**, if an AI may see their data. An email is enough:

   > You may let an AI service (name it) read our table names, the lines of the Excel files we gave you, and the results of read-only questions to our database, to set up our reports. Names of people are / are not to be masked.

   Without that yes, do not start the AI, masked or not. Masked data is still theirs. Read "What masking does not hide" in `ANALYST.md` before you promise anything.
5. **The hours in which the server is busy**, so that you and the app stay out of them.

Do one report well rather than five badly. Ask which file costs them the most time and begin there.

## 2. Prepare your own PC (once)
You need Rust, Node and Claude Code. In the repository:

    cd web && npm ci && npm run build && cd ..
    cargo build --release -p engine -p app

This makes `target/release/engine` and `target/release/report-engine-app`. Put `engine` on the PATH. `engine setup` prints the short form of what follows.

## 3. Make the work folder (at the client, or over their VPN)
Your PC must reach the database. Copy the Excel files into a folder of their own, outside the work folder. Keep the address out of the command, because it holds the password:

    read -rs CLIENT_DB && export CLIENT_DB
    # type: mssql://report_reader:PASSWORD@SERVER:1433/TheDatabase
    engine open --db env:CLIENT_DB --books old-files --work client --mask

- MySQL is `mysql://...:3306/...`, PostgreSQL `postgres://...:5432/...`. Signs such as `@`, `/` or `#` in the password are written `%40`, `%2F`, `%23`.
- If it says that nobody vouches for the server's certificate, and the server is in the client's own network, add `?trust=yes` to the address.
- If it says that the server only knows old encryption: SQL Server 2012 and older without updates. The normal build cannot talk to it. `cargo build --release -p engine -p app --features source/odbc` with the "ODBC Driver 17 for SQL Server" is meant for it **[untested here]**.
- Leave `--mask` out only if the written yes covers names.
- Do this outside the busy hours. It reads the tables that the files point to.

Then read what it prints. **Check each list** against the file: number of lines, first and last date. With `--mask` it names the text columns that stay readable. Look through them, and run it again into a new folder with `--hide TABLE.COLUMN` for each one that names a person.

## 4. Let the AI work
    cd client
    claude
    /setup-company

It runs on your PC. It sees what is in the work folder (headings, table and column names, the lines of the old files without the dates kept aside) and the answers to its questions to the database, 40 rows each unless it asks for more, never over 5,000. What it reads goes to the AI service. It cannot change the database: one SELECT at a time, with limits, through `engine ask` and `engine prove`. The address and the password are kept outside the work folder. This is an agreement, not a lock: do not give it other permissions, and do not leave the old files beside it.

How long it takes was not measured on a real client. Look in once an hour. It ends with a list of what is settled and **questions for the client**.

## 5. Ask, then check yourself
Take its questions to the person who fills the file. Typical ones: "only branch 1, right?", "did the rate change on 1 April?", "these seven bills are not in your file: forgotten?". Give the answers to the AI and let it prove again.

Then, in your own terminal, from the folder above:

    engine prove --work client --out proven.json

This is the real check, on dates the AI never saw. Read it line by line. Do not argue with NOT ACCEPTED. `proven.json` holds real values of the client: never give it to an AI, never mail it, never put it in git.

## 6. Install the app on the client's PC
Build the Windows program on Linux (compiles; needs `gcc-mingw-w64-x86-64` and `rustup target add x86_64-pc-windows-gnu`):

    cargo build --release -p app --target x86_64-pc-windows-gnu

**[Untested on Windows.]** Under Wine the program started, read a file database and a PostgreSQL server, kept the password, made the workbooks and started again. Under Wine it could **not** connect to SQL Server or MySQL, which use encryption; whether that is Wine or the program is not known. So before the first visit, try it on a Windows PC of your own against a SQL Server. There is no installer, no signature and no automatic start.

1. Make `C:\ReportEngine` and put `report-engine-app.exe` in it. Windows may warn about an unknown publisher.
2. Make a shortcut on the desktop to `C:\ReportEngine\report-engine-app.exe --open`. A black window stays open; closing it stops the app. For a start with Windows, put the shortcut in the folder that `shell:startup` opens.
3. Start it. The browser shows `http://127.0.0.1:4870`. The page opens on this PC only, not from other PCs.
4. The first page asks for the company, your name and a password of at least 10 characters. That makes you the administrator.
5. **Set up**, part 1: kind of database, server, name, password, then Connect. The password goes to Windows' own store, for the Windows user who is signed in: always start the app as that user.
6. Open "Hours to leave the server alone" and fill in the busy hours.
7. **Set up**, part 2: add the same Excel files that you gave to `engine open`. Part 3: Load definitions, and choose `proven.json`. The app tests every rule again here.

A second company on one PC: a second folder, started with `--data C:\ReportEngine\other --port 4871`.

## 7. Approve, with the person beside you
On **Proof**, report by report:
- **Which rows are in this report** first. Open "Rows that do not fit" and ask about three of them.
- **Proved**: in use already. Click one or two and compare the examples with the file.
- **Check this**: not used until an administrator says so. Look at "Where it does not agree". Accept it if the differences are slips in the old file, and write why. Else "Reject: people type it".
- **People type this**: ask whether that is true.

Under "People and settings" add the people who will use it, as users, and set how many days later a blank can still be filled. Only administrators can correct a saved value, with a reason.

Then **Daily work**: choose yesterday, type the open cells, Save, **Generate workbook**. Open the file next to the one staff made for the same day and compare every column. That is the first Generated workbook. Let them keep both ways for a week.

If the definitions were written for the client's own kind of server, as in part 3, the app asks the server for each day. If they were written in SQLite, the app reads a copy of the needed tables: the screen says when it was read, and no workbook is made from a copy older than the date. Each day it reads small tables whole and the last five weeks of the big ones; once a week it reads everything. If somebody changes an older row of a big table, it can take up to a week to be seen; "Read everything again" on Set up brings it at once.

## 8. When a report or a column stays open
- **One column is NOT SURE.** Load the report anyway. The app shows the column as "waiting" and people type it, as they do now. Tell the client which one it is.
- **The rows are NOT ACCEPTED.** The report gives no rows in the app, however right its columns are. Leave that file as it was. The usual cause is a condition nobody wrote down: a branch, a type, a status, another date. Show the person five missing and five extra rows and ask what they have in common.
- **Too few old dates.** Ask for older files, or come back in a month.
- **Nothing in the database fits.** Then people type it. Say so; that is a right answer.
- Never list exceptions in the SELECT, never lower the bar, never accept a rule on Proof to get finished.

To change a rule later: change the `.sql` in the work folder, `engine prove`, load the new `proven.json`. What people typed stays.

## 9. Before you leave
- Everything typed is copied each night to `C:\ReportEngine\data\backups` (30 copies), which is on **the same disk**. Agree who copies that folder elsewhere.
- The `data` folder holds the client's figures. It belongs to them and stays there.
- On your PC, delete the work folder, `proven.json`, the old files and the folder in `~/.report-engine` whose name is in `client/engine.id`, unless you agreed in writing to keep them for changes. Keep the `.sql` and `.toml` files only: they hold rules, but table names are the client's too.
- Leave a page with your phone number, the names of the administrators, and which columns are typed.

## Not tested yet
A real Windows PC, encrypted connections from Windows, "Sign in as the Windows user", SQL Server before 2017 (2017 was tested at compatibility level 110), servers that only know old encryption, tables of many millions of rows through the daily copy, and the time a real client takes.
