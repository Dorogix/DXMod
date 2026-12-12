"""THIRD-PARTY.txt of the DXMod release folder (tools/package-release.sh).

Lists what the shipped programs contain and carries the licence texts and copyright notices the
licences ask for (MIT, BSD, ISC, Zlib, Apache-2.0, OFL, ...):

* Rust crates compiled into DXMod.exe, doryx-launch.exe, doryx-unrar.exe: normal dependencies
  walked from `cargo metadata`; licence files from each crate's source in the cargo registry.
* npm packages of the window (non-dev entries of app/package-lock.json): app/node_modules/<pkg>.
* usvfs (vendor/usvfs) and the libraries inside its binaries (Boost, spdlog, AsmJit).
* doryx-unrar.exe: its own MIT code and the UnRAR licence.

Equal texts are printed once: a section per distinct licence text with the packages it belongs
to and their differing copyright lines. A package without a licence file (or without the text of
a licence its SPDX expression needs) gets the standard text from tools/licenses and is marked.
No network, no extra tools: Python's standard library only.

Usage: python -I tools/third-party.py <metadata.json> <repo root> <out file> <version>
"""

import json
import os
import re
import sys
import textwrap

# Filled in once the repository is published.
GITHUB_URL = ""

SHIPPED = {"doryx-app": "DXMod.exe", "doryx-launch": "doryx-launch.exe", "doryx-unrar": "doryx-unrar.exe"}

# Standard texts in tools/licenses, by SPDX id.
CANON_FILES = {
    "Apache-2.0": "Apache-2.0.txt",
    "MIT": "MIT.txt",
    "BSD-2-Clause": "BSD-2-Clause.txt",
    "BSD-3-Clause": "BSD-3-Clause.txt",
    "ISC": "ISC.txt",
    "Zlib": "Zlib.txt",
    "Unicode-3.0": "Unicode-3.0.txt",
    "OFL-1.1": "OFL-1.1.txt",
    "BSL-1.0": "BSL-1.0.txt",
    "MPL-2.0": "MPL-2.0.txt",
}
# Preference when a package needs a standard text and its expression offers a choice.
PREFER = ["MIT", "Apache-2.0", "BSD-3-Clause", "BSD-2-Clause", "ISC", "Zlib", "Unicode-3.0", "MPL-2.0", "BSL-1.0", "OFL-1.1"]

LICENSE_NAME = re.compile(r"^(licen[cs]e|copying|notice|copyright|unlicense)", re.I)

WIDTH = 100


def read_text(path):
    with open(path, "rb") as f:
        raw = f.read()
    for enc in ("utf-8-sig", "cp1252", "latin-1"):
        try:
            return raw.decode(enc).replace("\r\n", "\n").replace("\r", "\n")
        except UnicodeDecodeError:
            continue
    return raw.decode("latin-1")


def is_copyright_line(line):
    """A line that states a copyright ("Copyright (c) 2016 X", "© 2020 Y"), not licence prose."""
    s = line.strip().lstrip("#*>- ").strip()
    m = re.match(r"(?i)^(copyright|\(c\)|©)\s*(.*)$", s)
    if not m or len(s) > 300:
        return False
    if s.upper() == s and not re.search(r"\d", s):
        return False  # a heading: "COPYRIGHT AND PERMISSION NOTICE"
    if re.search(r"\[yyyy\]|\{yyyy\}|<year>|\[year\]|\{year\}|\[name of copyright owner\]", s, re.I):
        return False  # the Apache appendix template, a placeholder
    rest = m.group(2)
    if re.match(r"(?i)(holder|notice|owner|law|statement|licen[cs]e|protection|and|or|of|to|is|in|the copyright)\b", rest):
        return False  # licence prose: "Copyright Holder(s) and the Author(s) ...", "copyright notice ..."
    if m.group(1).lower() != "copyright":
        # "(c) 2016 X" / "© 2020 Y"; "(c) You must retain ..." is clause (c) of Apache-2.0.
        return bool(re.match(r"\d{4}", rest))
    return bool(re.search(r"\d{4}|\(c\)|©", s, re.I) or rest[:1].isupper())


TITLE = re.compile(r"(?i)^\W*(the\s+)?(mit|isc|zlib|bsd[\w\s-]*|0bsd)\s+licen[cs]e(\s*\(\w+\))?\W*$")
RIGHTS = re.compile(r"(?i)^\W*all rights reserved\.?\W*$")


def split_notice(text):
    """(copyright lines, body without them)."""
    cr, body = [], []
    for line in text.split("\n"):
        if is_copyright_line(line):
            if "free software foundation" in line.lower():
                continue  # the copyright of the GPL text itself, not of the package
            cr.append(re.sub(r"\s+", " ", line.strip().lstrip("#*>- ").strip()))
        elif RIGHTS.match(line):
            continue
        else:
            body.append(line.rstrip())
    out = "\n".join(body).strip("\n")
    out = re.sub(r"\n{3,}", "\n\n", out)
    return cr, out


def norm(text):
    """Comparison key of a licence body: words only, lower case, no titles."""
    lines = [l for l in text.split("\n") if not TITLE.match(l.strip())]
    t = " ".join(lines).lower()
    t = re.sub(r"https://", "http://", t)
    t = re.sub(r"[^a-z0-9]+", " ", t)
    return t.strip()


def apache_terms(key):
    """The Apache-2.0 terms (from the title to END OF TERMS), so that copies with and without a
    heading or the appendix match."""
    key = key.replace("apache org licenses license 2 0", "apache org licenses")
    start = key.find("apache license version 2 0 january 2004")
    if start < 0:
        return key
    end = key.find("end of terms and conditions")
    if end < 0:
        # Some copies stop after section 9 without the closing line.
        end = key.find("appendix how to apply")
        end = len(key) if end < 0 else end
        return key[start:end].strip() + " end of terms and conditions"
    return key[start : end + len("end of terms and conditions")]


def detect(key):
    """SPDX ids whose text is in this (normalized) file."""
    found = set()
    if "terms and conditions for use reproduction and distribution" in key and "apache license" in key:
        found.add("Apache-2.0")
    if "llvm exceptions to the apache 2 0 license" in key:
        found.add("LLVM-exception")
    if "permission is hereby granted free of charge to any person obtaining a copy" in key and "unicode" not in key:
        if "the above copyright notice and this permission notice shall be included" in key:
            found.add("MIT")
        else:
            found.add("MIT-0")
    if "redistribution and use in source and binary forms" in key:
        if re.search(r"neither the name|names of its contributors|name of the copyright holder", key):
            found.add("BSD-3-Clause")
        else:
            found.add("BSD-2-Clause")
    if "permission to use copy modify and or distribute this software for any purpose with or without fee is hereby granted" in key:
        found.add("ISC" if "provided that the above copyright notice" in key else "0BSD")
    if "altered source versions must be plainly marked" in key:
        found.add("Zlib")
    if "free and unencumbered software released into the public domain" in key:
        found.add("Unlicense")
    if "unicode license v3" in key or ("unicode inc" in key and "data files" in key and "permission is hereby granted" in key):
        found.add("Unicode-3.0")
    if "mozilla public license version 2 0" in key:
        found.add("MPL-2.0")
    if "boost software license version 1 0" in key:
        found.add("BSL-1.0")
    if "cc0" in key or "creative commons legal code" in key:
        found.add("CC0-1.0")
    if "gnu general public license" in key and "version 3 29 june 2007" in key:
        found.add("GPL-3.0")
    if "sil open font license" in key:
        found.add("OFL-1.1")
    if "community data license agreement permissive version 2 0" in key:
        found.add("CDLA-Permissive-2.0")
    if "bzip2" in key and "julian seward" in key:
        found.add("bzip2-1.0.6")
    return found


def conjuncts(expr):
    """`(A OR B) AND C` -> [[A, B], [C]]; `/` means OR; `X WITH e` counts as X."""
    if not expr:
        return []
    expr = expr.replace("/", " OR ")
    expr = re.sub(r"(GPL-\d\.\d)(-or-later|-only|\+)", r"\1", expr)
    parts, depth, cur = [], 0, ""
    tokens = re.split(r"(\(|\)|\s+AND\s+)", expr)
    for tok in tokens:
        if tok == "(":
            depth += 1
        elif tok == ")":
            depth -= 1
        if re.fullmatch(r"\s+AND\s+", tok or "") and depth == 0:
            parts.append(cur)
            cur = ""
        else:
            cur += tok
    parts.append(cur)
    out = []
    for p in parts:
        alts = [re.sub(r"\s+WITH\s+.*$", "", a.strip(" ()")).strip() for a in re.split(r"\s+OR\s+", p.strip(" ()"))]
        out.append([a for a in alts if a])
    return out


def wrap(prefix, items, indent="  "):
    text = prefix + ", ".join(items)
    return textwrap.wrap(text, WIDTH, subsequent_indent=indent, break_on_hyphens=False, break_long_words=False)


class Package:
    def __init__(self, kind, name, version, license_expr, folder, where, authors):
        self.kind = kind  # "crate" | "npm"
        self.name = name
        self.version = version
        self.license = license_expr or "(не указана)"
        self.folder = folder
        self.where = where
        self.authors = authors
        self.label = f"{name} {version}"
        self.copyrights = []
        self.standard = []  # SPDX ids whose standard text was attached (no file in the package)


class Group:
    def __init__(self, title, body, canon=None):
        self.title = title
        self.body = body
        self.canon = canon
        self.members = []  # (package, note)
        self.copyrights = {}  # line -> [labels]


def main():
    meta_path, root, out_path, version = sys.argv[1:5]
    canon_dir = os.path.join(root, "tools", "licenses")
    meta = json.load(open(meta_path, encoding="utf-8"))

    # ---------------------------------------------------------------- crates in the programs
    by_id = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    members = set(meta["workspace_members"])
    users = {}
    for name, exe in SHIPPED.items():
        roots = [p for p in meta["packages"] if p["name"] == name and p["id"] in members]
        if not roots:
            raise SystemExit(f"third-party: no workspace package {name}")
        stack, seen = [roots[0]["id"]], set()
        while stack:
            pid = stack.pop()
            if pid in seen:
                continue
            seen.add(pid)
            if pid not in members:
                users.setdefault(pid, set()).add(exe)
            for d in nodes[pid]["deps"]:
                if any(k["kind"] is None for k in d["dep_kinds"]):
                    stack.append(d["pkg"])
    crates = []
    for pid, exes in users.items():
        p = by_id[pid]
        crates.append(
            Package("crate", p["name"], p["version"], p.get("license"), os.path.dirname(p["manifest_path"]),
                    ", ".join(sorted(exes)), [a for a in p.get("authors") or []])
        )
    crates.sort(key=lambda c: (c.name.lower(), c.version))

    # ---------------------------------------------------------------- npm packages of the window
    lock = json.load(open(os.path.join(root, "app", "package-lock.json"), encoding="utf-8"))
    npm = []
    for key, v in lock["packages"].items():
        if not key or v.get("dev"):
            continue
        name = re.sub(r"^.*node_modules/", "", key)
        folder = os.path.join(root, "app", key)
        authors = []
        pj = os.path.join(folder, "package.json")
        if os.path.isfile(pj):
            a = json.load(open(pj, encoding="utf-8")).get("author")
            if isinstance(a, dict):
                a = " ".join(x for x in [a.get("name"), f"<{a['email']}>" if a.get("email") else None] if x)
            if a:
                authors.append(a)
        npm.append(Package("npm", name, v.get("version", "?"), v.get("license"), folder, "DXMod.exe (окно)", authors))
    npm.sort(key=lambda n: n.name.lower())

    # ---------------------------------------------------------------- canonical texts
    canon = {}
    for spdx, fname in CANON_FILES.items():
        text = read_text(os.path.join(canon_dir, fname))
        _, body = split_notice(text)
        body = "\n".join(l for l in body.split("\n") if "<year>" not in l and "<owner>" not in l).strip("\n")
        key = norm(body)
        canon[spdx] = (body, apache_terms(key) if spdx == "Apache-2.0" else key)
    gpl_key = norm(split_notice(read_text(os.path.join(root, "LICENSE")))[1])

    groups = {}
    order = []

    def group_for(key, title, body, spdx=None):
        if key not in groups:
            groups[key] = Group(title, body, spdx)
            order.append(key)
        return groups[key]

    def add(pkg, text, note=None):
        cr, body = split_notice(text)
        key = norm(body)
        found = detect(key)
        g = None
        for spdx, (cbody, ckey) in canon.items():
            k = key
            if spdx == "Apache-2.0":
                # Apache with or without heading / appendix, but nothing more (no other licence
                # in the same file, no long extra text).
                k = apache_terms(key)
                if found - {"Apache-2.0"} or len(key.split()) - len(k.split()) > 200:
                    continue
            if k == ckey:
                g = group_for("canon:" + spdx, spdx, cbody, spdx)
                break
        if g is None and key == gpl_key:
            g = group_for("canon:GPL-3.0", "GPL-3.0", None, "GPL-3.0")
        if g is None:
            if not key:
                g = None  # copyright lines only (e.g. a COPYRIGHT file): notices, no text
            else:
                title = " + ".join(sorted(found)) if found else "особый текст"
                g = group_for("text:" + key, title, body)
        if g is not None:
            g.members.append((pkg, note))
            for line in cr:
                g.copyrights.setdefault(line, [])
                if pkg.label not in g.copyrights[line]:
                    g.copyrights[line].append(pkg.label)
        for line in cr:
            if line not in pkg.copyrights:
                pkg.copyrights.append(line)
        return found

    warnings = []
    for pkg in crates + npm:
        found = set()
        files = sorted(f for f in os.listdir(pkg.folder) if LICENSE_NAME.match(f) and os.path.isfile(os.path.join(pkg.folder, f)))
        for f in files:
            path = os.path.join(pkg.folder, f)
            if f.lower().endswith(".spdx"):
                # SPDX metadata, not a licence text: only its copyright line is used.
                for m in re.finditer(r"(?m)^PackageCopyrightText:\s*(?:<text>)?\s*(.+?)\s*(?:</text>)?$", read_text(path)):
                    cline = m.group(1).strip()
                    cline = cline if re.match(r"(?i)copyright", cline) else f"Copyright (c) {cline}"
                    if cline not in pkg.copyrights:
                        pkg.copyrights.append(cline)
                continue
            found |= add(pkg, read_text(path))
        if "LLVM-exception" in found:
            found.add("Apache-2.0")
        for alts in conjuncts(pkg.license if pkg.license != "(не указана)" else ""):
            if any(a in found for a in alts):
                continue
            pick = next((a for a in PREFER if a in alts), None)
            if pick is None and "GPL-3.0" in alts:
                # The GPL text ships as LICENSE: the package is listed under it.
                g = group_for("canon:GPL-3.0", "GPL-3.0", None, "GPL-3.0")
                g.members.append((pkg, "текст GPL — в файле LICENSE"))
                continue
            if pick is None:
                warnings.append(f"{pkg.label}: нет текста лицензии {' OR '.join(alts)}")
                continue
            pkg.standard.append(pick)
            note = "файла лицензии в пакете нет — приложен стандартный текст" if not files or all(
                f.lower().endswith(".spdx") for f in files) else f"текста {pick} в пакете нет — приложен стандартный"
            g = group_for("canon:" + pick, pick, canon[pick][0], pick)
            g.members.append((pkg, note))
            for cline in pkg.copyrights:
                g.copyrights.setdefault(cline, [])
                if pkg.label not in g.copyrights[cline]:
                    g.copyrights[cline].append(pkg.label)

    # ---------------------------------------------------------------- the file
    unrar_sys = next((p for p in meta["packages"] if p["name"] == "unrar_sys"), None)
    if unrar_sys is None:
        raise SystemExit("third-party: unrar_sys is not in cargo metadata")
    unrar_license = read_text(os.path.join(os.path.dirname(unrar_sys["manifest_path"]), "vendor", "unrar", "license.txt"))

    src_zip = f"DXMod-{version}-src.zip"
    L = []
    line = L.append

    def rule(title):
        line("")
        line(title)
        line("-" * min(len(title), WIDTH))

    line("DXMod — сторонние компоненты и лицензии")
    line("=" * 40)
    line("")
    line("Лицензия и исходный код DXMod")
    line("-" * 29)
    for l in textwrap.wrap(
        "DXMod (DXMod.exe, doryx-launch.exe) — свободная программа: её можно распространять и изменять на условиях "
        "GNU General Public License версии 3 или (по вашему выбору) любой более поздней версии. Текст лицензии — в "
        "файле LICENSE рядом с программой. DXMod распространяется БЕЗ КАКИХ-ЛИБО ГАРАНТИЙ.", WIDTH):
        line(l)
    line("")
    for l in textwrap.wrap(
        "Арт и знаки DoryX (персонаж, луна, сакура, логотип «DX», иконки, оформление) — не под GPL: © DoryX, все права "
        "защищены; их можно распространять только в составе неизменённого DXMod. Условия — в файле ASSETS-LICENSE.txt "
        "рядом с программой. Поддержать автора: https://boosty.to/doryx", WIDTH):
        line(l)
    line("")
    for l in textwrap.wrap(
        f"Исходный код именно этой версии ({version}) — в архиве {src_zip}, который выкладывается вместе с "
        f"установщиком DXMod-Setup-{version}.exe.", WIDTH):
        line(l)
    if GITHUB_URL:  # only once the repository is public: never a placeholder in a shipped file
        line("Исходный код есть и на GitHub: " + GITHUB_URL)
    line("")
    for l in textwrap.wrap(
        "doryx-unrar.exe — отдельная программа распаковки RAR: собственный код DXMod под лицензией MIT (раздел 5) и "
        "библиотека UnRAR под лицензией UnRAR (раздел 6). Лицензия UnRAR несовместима с GPL при связывании, поэтому "
        "DXMod.exe не содержит кода UnRAR и только запускает doryx-unrar.exe как отдельный процесс.", WIDTH):
        line(l)
    line("")
    line("Содержание")
    line("  1. Библиотеки Rust: имя, версия, лицензия, в какой программе")
    line("  2. Пакеты npm окна DXMod")
    line("  3. usvfs и библиотеки внутри него")
    line("  4. Тексты лицензий и уведомления об авторских правах (одинаковые тексты — один раз)")
    line("  5. Лицензия собственного кода doryx-unrar.exe (MIT)")
    line("  6. Лицензия UnRAR")

    rule(f"1. Библиотеки Rust ({len(crates)})")
    for c in crates:
        mark = " [стандартный текст: " + ", ".join(c.standard) + "]" if c.standard else ""
        line(f"{c.label} — {c.license} — {c.where}{mark}")

    rule(f"2. Пакеты npm окна DXMod ({len(npm)}, собраны внутрь DXMod.exe)")
    for n in npm:
        mark = " [стандартный текст: " + ", ".join(n.standard) + "]" if n.standard else ""
        line(f"{n.label} — {n.license}{mark}")

    rule("3. usvfs 0.5.6.1 (папка usvfs\\: usvfs_x64.dll, usvfs_x86.dll, usvfs_proxy_x64.exe, usvfs_proxy_x86.exe)")
    for l in [
        "Виртуальная файловая система Mod Organizer 2 — GPL-3.0-or-later (полный текст GPL — в файле LICENSE).",
        "Copyright (C) 2015-2017 Sebastian Herbord (файл LICENSE usvfs v0.5.6.1) и участники проекта Mod Organizer 2.",
        "Лицензия usvfs дополнительно (раздел 7 GPL) разрешает распространять неизменённые двоичные файлы",
        "библиотеки с уведомлением об авторских правах и ссылкой на репозиторий — они приведены здесь.",
        "Исходный код: https://github.com/ModOrganizer2/usvfs (версия 0.5.6.1; файлы взяты без изменений из",
        "Mod Organizer 2 2.5.2).",
        "",
        "Сторонние библиотеки usvfs v0.5.6.1 (по .gitmodules, vsbuild\\external_dependencies.props и каталогу",
        "licenses\\ репозитория usvfs; тексты их лицензий — в https://github.com/ModOrganizer2/usvfs/tree/v0.5.6.1/licenses):",
        "  * Boost 1.85.0 — Boost Software License 1.0 (текст — в разделе 4, «BSL-1.0»).",
        "  * spdlog (подмодуль, коммит 27cb4c7) — MIT; Copyright (c) 2016 Gabi Melman (текст MIT — в разделе 4).",
        "  * fmt / cppformat (вместе со spdlog) — BSD-2-Clause; полный текст — ниже.",
        "  * AsmJit (подмодуль, коммит fb9f82c) — Zlib; Copyright (c) 2008-2024 The AsmJit Authors (раздел 4, «Zlib»).",
        "  * udis86 (подмодуль, форк ModOrganizer2, коммит df9323a) — BSD-2-Clause; полный текст — ниже.",
        "  googletest (licenses\\googletest.txt) нужен только для тестов usvfs и в эти файлы не входит.",
    ]:
        line(l)
    # udis86 and fmt (cppformat): their own texts from usvfs v0.5.6.1 licenses\ (tools/licenses/usvfs-*.txt), verbatim.
    for title, name in [("udis86 (в usvfs)", "usvfs-udis86.txt"), ("fmt / cppformat (в usvfs)", "usvfs-cppformat.txt")]:
        line("")
        line(f"--- {title} — лицензия из https://github.com/ModOrganizer2/usvfs/tree/v0.5.6.1/licenses ---")
        with open(os.path.join(canon_dir, name), encoding="utf-8") as fh:
            for text_line in fh.read().replace("\r\n", "\n").strip("\n").split("\n"):
                for l in (textwrap.wrap(text_line, WIDTH) or [""]):
                    line(l)
    # The usvfs libraries need these standard texts in section 4 too.
    for spdx, owner in [("BSL-1.0", "Boost 1.85.0 (в usvfs)"), ("MIT", "spdlog (в usvfs)"), ("Zlib", "AsmJit (в usvfs)")]:
        g = group_for("canon:" + spdx, spdx, canon[spdx][0], spdx)
        g.members.append((Package("usvfs", owner, "", spdx, None, "usvfs", []), None))
        cr = {"spdlog (в usvfs)": "Copyright (c) 2016 Gabi Melman", "AsmJit (в usvfs)": "Copyright (c) 2008-2024 The AsmJit Authors"}.get(owner)
        if cr:
            g.copyrights.setdefault(cr, []).append(owner)

    rule("4. Тексты лицензий и уведомления об авторских правах")
    for l in textwrap.wrap(
        "Каждый одинаковый текст лицензии приведён один раз. Под заголовком — к каким пакетам он относится и строки "
        "об авторских правах из их файлов лицензий (у пакетов без такой строки — авторы по Cargo.toml или "
        "package.json). Пометка «стандартный текст» — в пакете нет файла с этим текстом, приложен стандартный текст "
        "SPDX из tools/licenses DXMod.", WIDTH):
        line(l)

    def group_rank(key):
        g = groups[key]
        return (0 if g.canon else 1, -len(g.members), g.title)

    for n, key in enumerate(sorted(order, key=group_rank), 1):
        g = groups[key]
        labels = []
        notes = []
        for pkg, note in g.members:
            if pkg.label in labels:
                continue
            labels.append(pkg.label + (" (стандартный текст)" if note else ""))
            if note and note not in notes:
                notes.append(note)
        line("")
        line("=" * WIDTH)
        line(f"4.{n}. {g.title} — {len(labels)}")
        line("=" * WIDTH)
        for l in wrap("Относится к: ", labels):
            line(l)
        cr_lines = sorted(g.copyrights.items(), key=lambda kv: kv[0].lower())
        no_cr = []
        for pkg, _ in g.members:
            if not pkg.copyrights and pkg.kind in ("crate", "npm") and pkg.label not in [x[0] for x in no_cr]:
                no_cr.append((pkg.label, pkg.authors))
        if cr_lines or no_cr:
            line("Уведомления об авторских правах:")
            for text, pkgs in cr_lines:
                for l in wrap(f"  {text} — ", pkgs, "      "):
                    line(l)
            for label, authors in no_cr:
                who = "авторы — " + "; ".join(authors) if authors else "авторы не указаны"
                for l in wrap(f"  {label}: ", [who], "      "):
                    line(l)
        line("")
        if g.canon == "GPL-3.0":
            line("Полный текст GNU GPL версии 3 — в файле LICENSE рядом с программой.")
        else:
            for l in g.body.split("\n"):
                line(l.rstrip())

    rule("5. Лицензия собственного кода doryx-unrar.exe (MIT)")
    line("Copyright (c) 2026 DoryX")
    line("")
    mit = canon["MIT"][0]
    for l in mit.split("\n"):
        line(l)

    rule(f"6. Лицензия UnRAR (библиотека UnRAR в doryx-unrar.exe, из unrar_sys {unrar_sys['version']})")
    for l in unrar_license.rstrip().split("\n"):
        line(l.rstrip())
    line("")

    with open(out_path, "w", encoding="utf-8", newline="\r\n") as f:
        f.write("\n".join(L))
    for w in warnings:
        print(f"  third-party: ВНИМАНИЕ: {w}", file=sys.stderr)
    std = sum(1 for p in crates + npm if p.standard)
    print(f"  {len(crates)} crates, {len(npm)} npm packages, {len(order)} licence texts, "
          f"{std} packages with a standard text, {len(warnings)} warnings, {os.path.getsize(out_path)} bytes")
    return 1 if warnings else 0


if __name__ == "__main__":
    sys.exit(main())
