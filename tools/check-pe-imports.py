"""Checks that Windows programs do not need the Visual C++ Redistributable.

Reads the import table of each PE file given and fails (exit code 1) when one of them imports
VCRUNTIME*.dll, MSVCP*.dll or api-ms-win-crt-*.dll (the dynamic MSVC / Universal CRT): such a
program does not start on a clean Windows without the Visual C++ 2015-2022 Redistributable.

Usage: python -I tools/check-pe-imports.py [--list] [--allow-ucrt] file.exe [file.dll ...]
  --list        also print every imported DLL of every file
  --allow-ucrt  accept api-ms-win-crt-*.dll (the Universal CRT, part of Windows 10 and later);
                VCRUNTIME*/MSVCP* are still refused
"""

import re
import struct
import sys

FORBIDDEN = re.compile(r"^(vcruntime\d*|msvcp\d*|api-ms-win-crt-.*)(_\w+)?\.dll$", re.IGNORECASE)
UCRT = re.compile(r"^api-ms-win-crt-", re.IGNORECASE)


def imports(path):
    """Names of the DLLs in the import and delay-import tables of a PE file."""
    with open(path, "rb") as f:
        data = f.read()
    if data[:2] != b"MZ":
        raise ValueError("not a PE file (no MZ header)")
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("not a PE file (no PE signature)")
    sections_count = struct.unpack_from("<H", data, pe + 6)[0]
    opt_size = struct.unpack_from("<H", data, pe + 20)[0]
    opt = pe + 24
    magic = struct.unpack_from("<H", data, opt)[0]
    if magic == 0x20B:  # PE32+
        dirs = opt + 112
    elif magic == 0x10B:  # PE32
        dirs = opt + 96
    else:
        raise ValueError(f"unknown optional header magic {magic:#x}")
    sections = []
    sec = opt + opt_size
    for i in range(sections_count):
        vsize, va, rsize, raw = struct.unpack_from("<IIII", data, sec + i * 40 + 8)
        sections.append((va, max(vsize, rsize), raw))

    def offset(rva):
        for va, size, raw in sections:
            if va <= rva < va + size:
                return rva - va + raw
        raise ValueError(f"RVA {rva:#x} is outside every section")

    def cstr(off):
        end = data.index(b"\0", off)
        return data[off:end].decode("ascii", "replace")

    names = []
    # Directory 1: import table (20-byte descriptors, name RVA at +12).
    rva, size = struct.unpack_from("<II", data, dirs + 1 * 8)
    if rva and size:
        off = offset(rva)
        while True:
            desc = struct.unpack_from("<IIIII", data, off)
            if not any(desc):
                break
            names.append(cstr(offset(desc[3])))
            off += 20
    # Directory 13: delay-import table (32-byte descriptors, name RVA at +4).
    rva, size = struct.unpack_from("<II", data, dirs + 13 * 8)
    if rva and size:
        off = offset(rva)
        while True:
            desc = struct.unpack_from("<8I", data, off)
            if not any(desc):
                break
            names.append(cstr(offset(desc[1])))
            off += 32
    return names


def main(argv):
    listing = "--list" in argv
    allow_ucrt = "--allow-ucrt" in argv
    files = [a for a in argv if a not in ("--list", "--allow-ucrt")]
    if not files:
        print(__doc__.strip())
        return 2
    bad = False
    for path in files:
        try:
            dlls = imports(path)
        except (OSError, ValueError, struct.error) as e:
            print(f"{path}: cannot read the import table: {e}")
            bad = True
            continue
        forbidden = [d for d in dlls if FORBIDDEN.match(d) and not (allow_ucrt and UCRT.match(d))]
        if listing:
            print(f"{path}: {', '.join(dlls) or '(no imports)'}")
        if forbidden:
            print(f"{path}: needs the Visual C++ runtime: {', '.join(forbidden)}")
            bad = True
        elif not listing:
            print(f"{path}: ok ({len(dlls)} DLLs, no VC++ runtime{' except the Universal CRT' if allow_ucrt else ''})")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
