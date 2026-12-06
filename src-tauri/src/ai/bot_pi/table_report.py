"""Nuttle first-party bounded table report. Python standard library only."""
import argparse
import csv
import html
import io
import json
import pathlib
import posixpath
import zipfile
import xml.etree.ElementTree as ET
from decimal import Decimal, InvalidOperation

MAX_ROWS, MAX_COLS = 10000, 200


def bounded(rows):
    out = []
    for row in rows:
        if len(out) >= MAX_ROWS:
            raise ValueError("最多支持10000行，请先拆分文件")
        if len(row) > MAX_COLS:
            raise ValueError("最多支持200列")
        out.append([str(x) if x is not None else "" for x in row])
    if not out:
        raise ValueError("表格为空")
    return out


def load(path):
    suffix = path.suffix.lower()
    if suffix == ".xlsx":
        ns = {"s": "http://schemas.openxmlformats.org/spreadsheetml/2006/main"}
        with zipfile.ZipFile(path) as z:
            if len(z.infolist()) > 2000 or sum(x.file_size for x in z.infolist()) > 40 * 1024 * 1024:
                raise ValueError("XLSX解压大小超过限制")
            strings = []
            if "xl/sharedStrings.xml" in z.namelist():
                strings = ["".join(n.itertext()) for n in ET.fromstring(z.read("xl/sharedStrings.xml")).findall("s:si", ns)]
            book = ET.fromstring(z.read("xl/workbook.xml"))
            sheets = book.findall("s:sheets/s:sheet", ns)
            if not sheets:
                raise ValueError("没有可读工作表")
            rid = sheets[0].get("{http://schemas.openxmlformats.org/officeDocument/2006/relationships}id")
            relations = ET.fromstring(z.read("xl/_rels/workbook.xml.rels"))
            relation = next((x for x in relations if x.get("Id") == rid and x.get("TargetMode") != "External" and x.get("Type", "").endswith("/worksheet")), None)
            if relation is None:
                raise ValueError("第一张工作表不是可读取的数据表")
            target = relation.get("Target", "")
            sheet = posixpath.normpath(target.lstrip("/") if target.startswith("/") else "xl/" + target)
            if not sheet.startswith("xl/worksheets/") or not sheet.endswith(".xml") or "\\" in sheet:
                raise ValueError("工作表引用无效")
            rows = []
            for r in ET.fromstring(z.read(sheet)).findall(".//s:row", ns):
                row = []
                for c in r.findall("s:c", ns):
                    letters = "".join(x for x in c.get("r", "") if x.isalpha())
                    col = 0
                    for x in letters:
                        col = col * 26 + ord(x.upper()) - 64
                    if not 1 <= col <= MAX_COLS:
                        raise ValueError("XLSX列号越界")
                    while len(row) < col:
                        row.append("")
                    v = c.find("s:v", ns)
                    text = v.text or "" if v is not None else ""
                    if c.get("t") == "s":
                        text = strings[int(text)]
                    elif c.get("t") == "inlineStr":
                        text = "".join(n.text or "" for n in c.findall("s:is//s:t", ns))
                    row[col - 1] = text
                rows.append(row)
                if len(rows) > MAX_ROWS:
                    raise ValueError("最多支持10000行")
            return bounded(rows)
    data = path.read_bytes()
    try:
        text = data.decode("utf-8-sig")
    except UnicodeDecodeError:
        text = data.decode("gb18030")
    if suffix == ".json":
        value = json.loads(text)
        if not isinstance(value, list) or not value:
            raise ValueError("JSON需要非空数组")
        if len(value) >= MAX_ROWS:
            raise ValueError("最多支持10000行（包含表头）")
        if isinstance(value[0], dict):
            keys = []
            for item in value:
                if not isinstance(item, dict):
                    raise ValueError("JSON数组元素类型不一致")
                for k in item:
                    if k not in keys:
                        keys.append(k)
                    if len(keys) > MAX_COLS:
                        raise ValueError("最多支持200列")
            return bounded([keys] + [[item.get(k, "") for k in keys] for item in value])
        return bounded(value)
    if suffix not in (".csv", ".tsv"):
        raise ValueError("表格报告支持CSV、TSV、JSON、XLSX")
    return bounded(csv.reader(io.StringIO(text), delimiter="\t" if suffix == ".tsv" else ","))


def safe_cell(s):
    return "'" + s if s.lstrip().startswith(("=", "+", "-", "@")) else s



def write_xlsx(rows, path):
    def letter(n):
        out = ""
        while n:
            n, r = divmod(n - 1, 26)
            out = chr(65 + r) + out
        return out
    def xml(s):
        return html.escape("".join(c for c in s if c in "\n\r\t" or 32 <= ord(c) <= 0xD7FF or 0xE000 <= ord(c) <= 0xFFFD or 0x10000 <= ord(c) <= 0x10FFFF), quote=True)
    sheet = ['<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>']
    for i, row in enumerate(rows, 1):
        sheet.append('<row r="' + str(i) + '">' + "".join('<c r="' + letter(j) + str(i) + '" t="inlineStr"><is><t xml:space="preserve">' + xml(s) + '</t></is></c>' for j, s in enumerate(row, 1)) + '</row>')
    sheet.append('</sheetData></worksheet>')
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr('[Content_Types].xml', '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>')
        z.writestr('_rels/.rels', '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>')
        z.writestr('xl/workbook.xml', '<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>')
        z.writestr('xl/_rels/workbook.xml.rels', '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>')
        z.writestr('xl/worksheets/sheet1.xml', ''.join(sheet))


def report(path, output):
    rows = load(path)
    width = max(map(len, rows))
    stats = []
    for col in range(width):
        numbers = []
        for row in rows[1:]:
            try:
                value = Decimal(row[col].strip())
                if value.is_finite() and len(row[col]) <= 100:
                    numbers.append(value)
            except (InvalidOperation, IndexError):
                pass
        stats.append({"column": rows[0][col] if col < len(rows[0]) else str(col + 1), "numeric_count": len(numbers), "sum": str(sum(numbers)) if numbers else "", "mean": str(sum(numbers) / len(numbers)) if numbers else ""})
    output.mkdir(parents=True, exist_ok=True)
    with (output / "table.csv").open("w", encoding="utf-8-sig", newline="") as f:
        csv.writer(f).writerows([[safe_cell(s) for s in row] for row in rows])
    write_xlsx(rows, output / "table.xlsx")
    summary = {"source": path.name, "rows": len(rows) - 1, "columns": width, "statistics": stats, "worksheet": "first worksheet only; formulas use cached values" if path.suffix.lower() == ".xlsx" else ""}
    (output / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    esc = lambda s: html.escape(str(s), quote=True)
    cells = "".join("<tr>" + "".join("<td>" + esc(s) + "</td>" for s in row) + "</tr>" for row in rows[:201])
    statistics = "".join("<tr>" + "".join("<td>" + esc(s[k]) + "</td>" for k in ("column", "numeric_count", "sum", "mean")) + "</tr>" for s in stats)
    note = "XLSX仅读取第一张工作表的已缓存值，不计算公式。" if path.suffix.lower() == ".xlsx" else ""
    (output / "report.html").write_text('<!doctype html><meta charset="utf-8"><title>表格报告</title><style>body{font:16px system-ui;margin:40px;color:#263b34}table{border-collapse:collapse;margin:24px 0}td,th{padding:8px 14px;border:1px solid #cad5cf}h1{color:#4c705b}</style><h1>' + esc(path.name) + '</h1><p>' + str(len(rows) - 1) + ' 行 · ' + str(width) + ' 列。预览最多200行；原始文件未修改。' + note + '</p><h2>数值统计</h2><table><tr><th>列</th><th>数值个数</th><th>合计</th><th>平均</th></tr>' + statistics + '</table><h2>数据预览</h2><table>' + cells + '</table>', encoding="utf-8")
    print(json.dumps(summary, ensure_ascii=False))


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--input", required=True)
    p.add_argument("--output", required=True)
    args = p.parse_args()
    report(pathlib.Path(args.input), pathlib.Path(args.output))
