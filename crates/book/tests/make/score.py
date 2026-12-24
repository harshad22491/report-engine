"""python3 score.py <folder made by make.py> <regions program> [-v]: how much of the right answer the reader finds."""
import collections
import glob
import json
import os
import subprocess
import sys

norm = lambda s: "".join(c.lower() for c in str(s) if c.isalnum() or c == "%")


def val(v):
    if v == "Null" or v is None:
        return None
    if isinstance(v, dict):
        (k, x), = v.items()
        if k == "DateTime" and x.endswith("T00:00:00"):
            return x[:10]
        return round(float(x), 6) if k in ("Int", "Num") else x.strip() if isinstance(x, str) else x
    if isinstance(v, bool):
        return v
    if isinstance(v, (int, float)):
        return round(float(v), 6)
    if isinstance(v, str):
        return v.strip()[:10] if v.endswith("T00:00:00") else v.strip()
    return v


def compare(want, got):
    """Share of right cells (0..1) and what is wrong, in words."""
    names = [norm(f["heading"]) for f in got["fields"]]
    at, missing = [], []
    for h in want["fields"]:
        at.append(names.index(norm(h)) if norm(h) in names else None)
        if at[-1] is None:
            missing.append(h)
    extra = [f["heading"] for i, f in enumerate(got["fields"]) if i not in at]
    a = [tuple(None if i is None else val(v) for i, v in zip(at, r)) for r in want["rows"]]
    b = [tuple(None if i is None else val(r["cells"][i]["value"]) for i in at) for r in got["rows"]]
    same = sum((collections.Counter(a) & collections.Counter(b)).values())
    rows = 1.0 if not a and not b else 2 * same / max(1, len(a) + len(b))
    heads = (len(want["fields"]) - len(missing)) / max(1, len(want["fields"]) + len(extra))
    why = []
    if missing or extra:
        why.append(f"missing {missing} extra {extra}")
    for h, old in want.get("also", {}).items():
        have = [f.get("also", []) for f in got["fields"] if norm(f["heading"]) == norm(h)]
        if sorted(map(norm, old)) != sorted(map(norm, have[0] if have else [])):
            why.append(f"other headings of {h}: {have}")
            heads *= .99
    if want.get("notes") and not any(f.get("notes") for f in got["fields"]):
        why.append("nothing said about a day typed wrong")
        heads *= .99
    if rows < 1:
        d = list((collections.Counter(a) - collections.Counter(b)).elements())[:1] + list((collections.Counter(b) - collections.Counter(a)).elements())[:1]
        why.append(f"rows {len(a)} wanted {len(b)} got {same} same, e.g. {d}")
    return rows * heads, "; ".join(why)


def main(folder, tool, verbose):
    total = perfect = regions = found = 0
    bad = []
    for j in sorted(glob.glob(f"{folder}/*.json")):
        c = json.load(open(j))
        p = subprocess.run([tool, "--json"] + [os.path.join(folder, f) for f in c["files"]], capture_output=True, text=True)
        got = json.loads(p.stdout) if p.returncode == 0 else []
        total += 1
        why, left, ok = [], list(range(len(got))), p.returncode == 0
        if p.returncode:
            why.append(p.stderr[-300:])
        for want in c["want"]:
            regions += 1
            best = max(((*compare(want, got[i]), i) for i in left), key=lambda x: x[0], default=(0, "nothing found", None))
            if best[2] is not None:
                left.remove(best[2])
            if best[0] > .9999:
                found += 1
            else:
                ok = False
                why.append(f"{best[0]:.2f} {best[1]}")
        if left:
            ok = False
            why.append("extra regions " + str([(got[i]["id"], [f["heading"] for f in got[i]["fields"]], len(got[i]["rows"])) for i in left]))
        perfect += ok
        if not ok:
            bad.append((os.path.basename(j)[:-5], why))
    for n, why in bad:
        print(n)
        for x in why if verbose else []:
            print("   ", x[:600])
    print(f"cases {perfect}/{total} = {perfect / max(1, total):.1%}, regions {found}/{regions} = {found / max(1, regions):.1%}")
    return perfect / max(1, total)


if __name__ == "__main__":
    share = main(sys.argv[1], sys.argv[2], "-v" in sys.argv)
    sys.exit(share < .97)
