"""Packs made-up practice companies for the try-it page. samples.py <folder> <out> <company>[=<book>,<book>]..."""
import json, struct, sys, tomllib
from pathlib import Path

folder, out, names = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3:]
companies, files = [], []
def packed(p):
    files.append(p.read_bytes())
    return {"name": p.name, "len": len(files[-1])}
for name in names:
    name, _, only = name.partition("=")
    only = [x.strip().lower() for x in only.split(",") if x.strip()]
    chosen = lambda x: not only or any(x.lower().startswith(o) or o.startswith(x.lower()) for o in only)
    at = folder / name
    about = tomllib.loads((at / "company.toml").read_text(encoding="utf-8"))
    books = sorted(p for p in (at / "books").iterdir() if p.suffix.lower() in (".xlsx", ".xlsm", ".xls") and chosen(p.stem))
    if only:  # in the order asked for
        books.sort(key=lambda p: next(i for i, o in enumerate(only) if p.stem.lower().startswith(o) or o.startswith(p.stem.lower())))
    companies.append({
        "id": name, "name": about["name"], "trade": about["trade"], "today": about["snapshot"],
        "reports": [[k, v if isinstance(v, str) else v.get("about", "")] for k, v in about.get("reports", {}).items() if chosen(k)],
        "data": [packed(at / "db.sqlite")], "books": [packed(p) for p in books],
    })
head = json.dumps(companies).encode()
# As the messages to the engine: length, JSON, then the bytes of the files in the order they are named.
out.write_bytes(struct.pack("<I", len(head)) + head + b"".join(files))
print(f"{len(companies)} companies, {out.stat().st_size / 1e6:.1f} MB before packing")
