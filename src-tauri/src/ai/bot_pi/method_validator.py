"""Independent synthetic-fixture validator; never accepts a user-provided program."""
import csv
import hashlib
import io
import json
import pathlib
import subprocess
import sys
import zipfile


def validate(script, root):
    cases = []

    def case(name, content, suffix, rows=None, columns=None, sums=None):
        folder = root / name
        folder.mkdir()
        source = folder / ("input" + suffix)
        source.write_text(content, encoding="utf-8")
        before = hashlib.sha256(source.read_bytes()).hexdigest()
        output = folder / "output"
        p = subprocess.run([sys.executable, "-I", "-B", str(script), "--input", str(source), "--output", str(output)], capture_output=True, timeout=15)
        if rows is None:
            passed = p.returncode != 0 and not output.exists()
        else:
            names = ["report.html", "summary.json", "table.csv", "table.xlsx"]
            passed = p.returncode == 0 and all((output / n).is_file() for n in names)
            if passed:
                summary = json.loads((output / "summary.json").read_text(encoding="utf-8"))
                table = list(csv.reader(io.StringIO((output / "table.csv").read_text(encoding="utf-8-sig"))))
                with zipfile.ZipFile(output / "table.xlsx") as z:
                    passed = z.testzip() is None and "xl/worksheets/sheet1.xml" in z.namelist()
                passed = passed and summary["rows"] == rows and summary["columns"] == columns and len(table) == rows + 1
                if sums:
                    passed = passed and [s["sum"] for s in summary["statistics"]] == sums
                passed = passed and hashlib.sha256(source.read_bytes()).hexdigest() == before
        cases.append({"name": name, "passed": bool(passed), "exit_code": p.returncode})

    case("fresh-data", "item,amount\nA,7\nB,11\nC,-2\n", ".csv", 3, 2, ["", "16"])
    case("different-columns", "label\nalpha\nbeta\n", ".csv", 2, 1, [""])
    case("header-only", "item,amount\n", ".csv", 0, 2, ["", ""])
    case("empty", "", ".csv")
    case("invalid-type", "not a table", ".txt")
    return {"validator": "table-report-v1", "passed": all(x["passed"] for x in cases), "cases": cases}


if __name__ == "__main__":
    try:
        result = validate(pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]))
    except Exception as e:
        result = {"validator": "table-report-v1", "passed": False, "error": str(e)}
    print(json.dumps(result, ensure_ascii=False))
    sys.exit(0 if result["passed"] else 1)
